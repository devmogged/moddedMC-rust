"""Keep merchant operand evidence distinct from reviewed Survival scenarios."""

import hashlib
import json
import tomllib
import unittest
from pathlib import Path
from types import SimpleNamespace
from unittest.mock import patch

import port_classfile
import port_hooks
import port_recovery
import port_trades as trades

ROOT = Path(__file__).resolve().parents[1]
SPEC = ROOT / "tests/fixtures/quark-fisherman-legs.toml"
EVENT = "net/neoforged/neoforge/event/village/VillagerTradesEvent"
METHOD = ("sample/Food", "offers", f"(L{EVENT};)V")
FIELD = ("GETSTATIC", "sample/Food", "ROOT", "Lnet/minecraft/world/item/Item;")
BUY = [("NEW", trades.BUY[0]), ("DUP",), FIELD, ("INT", "3"), ("INT", "5"), ("INT", "2"),
       ("INVOKESPECIAL", *trades.BUY)]
SAMPLE = dict(name="market", mods=["roots"], trade=dict(profession="farmer", level=2, item="roots:veg/root",
                                                        carrier="minecraft:beetroot", count=3, max_uses=5, xp=2))


def report(methods):
    return dict(offers=list(trades.survey(methods)))


class MerchantFactories(unittest.TestCase):
    def test_static_factory_and_deferred_field_are_not_registry_ids(self):
        holder = "example/DeferredItem"
        code = [("LOAD", "1"), ("GETSTATIC", "example/Crops", "ROOT", f"L{holder};"),
                ("INVOKEVIRTUAL", holder, "get", "()Ljava/lang/Object;"), ("CHECKCAST", "example/Plant"),
                ("INT", "5"), ("INVOKESTATIC", "example/Offers", "buy", "(Lexample/Plant;I)Lexample/Offer;")]
        start, call = port_classfile.factory_inputs(code, len(code))
        self.assertEqual(start, 1)
        self.assertEqual(call["call"], code[-1][1:])
        self.assertEqual(call["arguments"], [dict(field=code[1][1:], getter=code[2][1:], cast="example/Plant"), 5])
        for replacement in [("LOAD", "1"), ("?",), ("FLOAT", "1"), ("IFNE", "0")]:
            with self.subTest(op=replacement), self.assertRaises(ValueError):
                port_classfile.factory_inputs([*code[:-2], replacement, code[-1]], len(code))

    def test_nested_uncaptured_listing_only(self):
        key = ("sample/Food", "lambda$offers$0", trades.LAMBDA)
        handle = ("LAMBDA", "getOffer", trades.OFFERS, "STATIC", *key)
        body = [("STATIC",), ("NEW", "example/Offer"), ("DUP",), ("NEW", "example/Cost"), ("DUP",),
                FIELD, ("INT", "7"), ("INVOKESPECIAL", "example/Cost", "<init>", "(Lexample/Plant;I)V"),
                ("FLOAT", "0.05"), ("INVOKESPECIAL", "example/Offer", "<init>", "(Lexample/Cost;F)V"),
                ("ARETURN",)]
        def addition(factory, ops):
            methods = {METHOD: [("STATIC",), ("LOAD", "1"), factory, trades.ADD], key: ops}
            return report(methods)["offers"][0]["additions"][0]
        evidence = addition(handle, body)
        self.assertEqual(evidence["factory"], key)
        self.assertEqual(evidence["arguments"][0]["arguments"], [dict(field=FIELD[1:]), 7])
        self.assertEqual(evidence["arguments"][1], 0.05)
        self.assertIn("review", addition(handle, [body[0], ("IFEQ", "2"), *body[1:]]))
        self.assertIn("review", addition(handle, body[:3] + [("NEW", "other/Cost")] + body[4:]))
        self.assertIn("review", addition(handle, []))
        captured = (*handle[:2], "(I)" + trades.OFFERS[2:], *handle[3:])
        self.assertIn("review", addition(captured, body))

    def test_check_requires_one_reviewed_direct_price_and_guard(self):
        levels = "it/unimi/dsi/fastutil/ints/Int2ObjectMap"
        body = [("STATIC",), ("LOAD", "0"), ("INVOKEVIRTUAL", EVENT, "getType", f"()L{trades.PROFESSION};"),
                ("GETSTATIC", trades.PROFESSION, "FARMER", f"L{trades.PROFESSION};"), ("IF_ACMPNE", "18"),
                ("LOAD", "0"), ("INVOKEVIRTUAL", EVENT, "getTrades", f"()L{levels};"), ("INT", "2"),
                ("INVOKEINTERFACE", levels, "get", "(I)Ljava/lang/Object;"), ("CHECKCAST", "java/util/List"),
                *BUY, trades.ADD, ("POP",), ("RETURN",)]
        methods = {METHOD: body}
        offers = report(methods)
        row = offers["offers"][0]
        source = dict(handler=row["handler"], method_sha256=row["method_sha256"], field="sample/Food.ROOT",
                      item="roots:veg/root")
        policy = dict(ROOT=source)
        hooks = {source["handler"]: dict(scenarios=["market"])}
        selected = trades.select(offers, methods, policy)
        trades.check(SAMPLE, selected, policy, hooks)
        output = trades.module(selected).decode()
        self.assertIn("const ROOT: Trade<'static>", output)
        self.assertIn('cost: "roots:veg/root"', output)
        self.assertIn("cost_count: 3", output)
        self.assertIn("max_uses: 5", output)
        self.assertIn("xp: 2", output)
        for change in (dict(profession="mason"), dict(level=1), dict(count=2), dict(max_uses=8), dict(xp=3)):
            with self.subTest(change=change), self.assertRaises(ValueError):
                trades.check(dict(SAMPLE, trade=SAMPLE["trade"] | change), selected, policy, hooks)
        with self.assertRaisesRegex(ValueError, "field"):
            trades.select(offers, methods, dict(ROOT=dict(source, field="sample/Food.OTHER")))
        for policy in (dict(A=source, B=source), dict(ROOT=dict(source, item='roots:bad"')),
                       {"X;Y": source}, dict(ROOT=dict(source, handler="missing"))):
            with self.subTest(policy=policy), self.assertRaises(ValueError):
                trades.select(offers, methods, policy)
        changed = {METHOD: [*body[:4], ("IF_ACMPEQ", "18"), *body[5:]]}
        with self.assertRaisesRegex(ValueError, "handler"):
            trades.select(report(changed), changed, dict(ROOT=source))
        for index, op in [(4, ("IF_ACMPEQ", "18")), (5, ("LOAD", "1")), (7, ("INT", "6")),
                          (7, ("LOAD", "1")), (8, ("INVOKEINTERFACE", "other/List", "get", "(I)Ljava/lang/Object;")),
                          (13, ("INT", "0"))]:
            mutated = {METHOD: [*body[:index], op, *body[index + 1:]]}
            evidence = report(mutated)
            source["method_sha256"] = evidence["offers"][0]["method_sha256"]
            with self.subTest(index=index, op=op), self.assertRaises(ValueError):
                trades.select(evidence, mutated, dict(ROOT=source))
        extra = {METHOD: [*body[:-1], *BUY, trades.ADD, ("RETURN",)]}
        extra_report = report(extra)
        source["method_sha256"] = extra_report["offers"][0]["method_sha256"]
        with self.assertRaisesRegex(ValueError, "one direct"):
            trades.select(extra_report, extra, dict(ROOT=source))

    def test_versioned_handler_cannot_authorize_native_purchase(self):
        levels = "it/unimi/dsi/fastutil/ints/Int2ObjectMap"
        body = [("STATIC",), ("LOAD", "0"), ("INVOKEVIRTUAL", EVENT, "getType", f"()L{trades.PROFESSION};"),
                ("GETSTATIC", trades.PROFESSION, "FARMER", f"L{trades.PROFESSION};"), ("IF_ACMPNE", "18"),
                ("LOAD", "0"), ("INVOKEVIRTUAL", EVENT, "getTrades", f"()L{levels};"), ("INT", "2"),
                ("INVOKEINTERFACE", levels, "get", "(I)Ljava/lang/Object;"), ("CHECKCAST", "java/util/List"),
                *BUY, trades.ADD, ("POP",), ("RETURN",)]
        methods = {METHOD: body}
        original = report(methods)["offers"][0]
        policy = dict(ROOT=dict(handler=original["handler"], method_sha256=original["method_sha256"],
                                field="sample/Food.ROOT", item="roots:veg/root"))
        expected = trades.module(trades.select(report(methods), methods, policy))
        for shadow, blocked in ((None, False), ("META-INF/versions/21/other/Food.class", False),
                                ("META-INF/versions/non_numeric/sample/Food.class", False),
                                ("META-INF/versions/21/sample/Food.class", True)):
            with self.subTest(shadow=shadow):
                hashes = {("class", "sample/Food.class"): "base"}
                if shadow:
                    hashes["class", shadow] = "shadow"
                release = SimpleNamespace(sha256="exact", hashes=hashes)
                with patch.object(trades, "Release", return_value=release), \
                     patch.object(trades, "method_groups", return_value=iter([methods])):
                    scanned, actual_methods = trades.scan("synthetic", expected="exact")
                row, = scanned["offers"]
                self.assertEqual(scanned["sha256"], "exact")
                self.assertEqual(row["additions"], original["additions"])
                self.assertIs(actual_methods, methods)
                if blocked:
                    self.assertNotIn("method_sha256", row)
                    self.assertIn("version-specific", row["review"])
                    with self.assertRaisesRegex(ValueError, "handler"):
                        trades.select(scanned, actual_methods, policy)
                else:
                    self.assertEqual(row, original)
                    self.assertEqual(trades.module(trades.select(scanned, actual_methods, policy)), expected)

    def test_versioned_handler_keeps_existing_review(self):
        methods = {METHOD: [("STATIC",), ("RETURN",)]}
        original = report(methods)["offers"][0]
        self.assertIn("No direct listing", original["review"])
        self.assertIn("method_sha256", original)
        release = SimpleNamespace(sha256="exact", hashes={
            ("class", "sample/Food.class"): "base",
            ("class", "META-INF/versions/21/sample/Food.class"): "shadow",
        })
        with patch.object(trades, "Release", return_value=release), \
             patch.object(trades, "method_groups", return_value=iter([methods])):
            scanned, _ = trades.scan("synthetic", expected="exact")
        row, = scanned["offers"]
        self.assertEqual(row["review"], original["review"] + " Review version-specific merchant handler.")
        self.assertEqual(row["additions"], original["additions"])
        self.assertNotIn("method_sha256", row)

    def test_hook_candidates_do_not_grant_server_coverage(self):
        for family, operation in (("VillagerTrades", "villager_trades"), ("WandererTrades", "wandering_trades")):
            for alias in (f"net/neoforged/neoforge/event/village/{family}Event",
                          f"org/violetmoon/zeta/event/play/loading/Z{family}"):
                hook = dict(owner="foreign/Mod", method=f"handler(L{alias};)V", phase="play", targets=[alias])
                row = dict(port="mods/foreign", hooks=[hook])
                entry, = port_hooks.triage(row, port_hooks.aliases()).values()
                self.assertEqual(entry["operations"], [f"moddedmc:{operation}.register"])
                self.assertEqual(entry["evidence"], "unobserved")
                self.assertEqual(entry["activity"], "unknown")


class MerchantScenarios(unittest.TestCase):
    def test_checked_in_pair_and_unmodified_offer_origin(self):
        self.assertEqual(port_recovery.generate(SPEC, ROOT / "tests/scenarios", False), [])
        spec = tomllib.loads(SPEC.read_text())
        cases = port_recovery.render(spec)
        name = spec["name"]
        self.assertEqual(set(cases), {name + ".txt", name + "-disabled.txt"})
        # Scripts CI includes the independent fixture, not the native mod tree.
        # Pin the exact reviewed output here; --port --check also reads the
        # actual Rust file, field policy and handler-to-scenario bindings.
        fixed = {k: v for k, v in spec["trade"].items() if k not in {"carrier", "config"}}
        self.assertEqual(hashlib.sha256(trades.module(dict(CRAB_LEG=fixed))).hexdigest(),
                         "260fcfb815874bba6edae62a55ba3a23da2000368736765a94050209d4cbabd6")
        enabled, disabled = cases[name + ".txt"].decode(), cases[name + "-disabled.txt"].decode()
        for case in (enabled, disabled):
            self.assertNotIn("Offers:{", case)
            self.assertNotIn("save-all", case)
            self.assertEqual(case.count("\nstart\n"), 2)
            self.assertEqual(case.count('Slot:0b,id:"minecraft:cod",count:4'), 2)
        self.assertLess(enabled.index("slot 2 minecraft:air 0"), enabled.index("bot inventory-click 31"))
        self.assertEqual(enabled.count("uses:1,maxUses:12,xp:30,priceMultiplier:0.05f"), 2)
        self.assertEqual(enabled.count('Slot:2b,id:"minecraft:emerald",count:1'), 2)
        self.assertNotIn("inventory-click", disabled)
        self.assertNotIn("buy:", disabled)
        self.assertIn("Offers.Recipes[1]", disabled)
        self.assertEqual(disabled.count('Slot:1b,id:"quark:crab_leg",count:4'), 2)

    def test_binding_requires_both_cases_on_the_right_handler(self):
        spec = tomllib.loads(SPEC.read_text())
        entry = {k: v for k, v in spec["trade"].items() if k not in {"carrier", "config"}}
        handler = ".".join(METHOD[:2]) + METHOD[2]
        policy = dict(FOOD=dict(handler=handler))
        selected = dict(FOOD=entry)
        checks = ["quark-fisherman-legs", "quark-fisherman-legs-disabled"]
        trades.check(spec, selected, policy, {handler: dict(scenarios=checks[::-1])})
        for hooks in ({}, {"other": dict(scenarios=checks)}, {handler: dict(scenarios=checks[:1])},
                      {handler: dict(scenarios=[checks[0], checks[0]])}, {handler: dict(scenarios=None)}):
            with self.subTest(hooks=hooks), self.assertRaisesRegex(ValueError, "linked trade scenarios"):
                trades.check(spec, selected, policy, hooks)

    def test_control_pool_cannot_inject_the_expected_offer(self):
        path = SPEC.with_suffix("")
        self.assertEqual(json.loads((path / "disabled.json").read_bytes()), {"addCrabLegToFishermanTrades": False})
        pool = path / "pool/data"
        files = {p.relative_to(pool).as_posix(): json.loads(p.read_bytes()) for p in pool.rglob("*.json")}
        control = files.pop("trade_probe/villager_trade/vanilla.json")
        self.assertEqual(control, dict(wants=dict(id="minecraft:emerald", count=1), gives=dict(id="minecraft:bread"),
                                       max_uses=1))
        self.assertEqual(files, {"minecraft/trade_set/fisherman/level_4.json":
                                 dict(amount=2, random_sequence="minecraft:trade_set/fisherman/level_4",
                                      trades="trade_probe:vanilla")})

    def test_other_profession_and_no_optional_configuration(self):
        cases = port_recovery.render(SAMPLE)
        self.assertEqual(set(cases), {"market.txt"})
        body = cases["market.txt"].decode()
        self.assertIn("target/mods/roots.mmc", body)
        self.assertIn('profession:"minecraft:farmer",level:2', body)
        self.assertIn('buy:{id:"roots:veg/root",count:3}', body)
        self.assertNotIn("quark", body)
        self.assertNotIn("config-file", body)

    def test_reject_invalid_or_ambiguous_fixture(self):
        for change in (dict(count=0), dict(count=65), dict(level=True), dict(level=6), dict(xp=-1),
                       dict(max_uses=2**31), dict(carrier="minecraft:emerald"), dict(config="../config.json"),
                       dict(item="roots:../outside"), dict(item="minecraft:beetroot"), dict(item="roots:a\nstop"),
                       dict(profession="fisherman\nstop"), dict(unknown=3)):
            with self.subTest(change=change), self.assertRaises(ValueError):
                port_recovery.render(dict(SAMPLE, trade=SAMPLE["trade"] | change))
        for change in (dict(mods=[]), dict(mods=["../../m"]), dict(name="aux"), dict(name="x\nstop"),
                       dict(source={}), dict(prepare="start")):
            with self.subTest(change=change), self.assertRaises(ValueError):
                port_recovery.render(SAMPLE | change)
