"""Keep fixed sale routing, configuration and gameplay evidence separate."""

import unittest

import port_hooks
import port_plan
import port_trades
import port_wanderer as w

OWNER = "demo/Market"
DESCRIPTOR = f"(L{w.EVENT};)V"
METHOD = (OWNER, "sell", DESCRIPTOR)
SITE = OWNER + ".sell" + DESCRIPTOR
BOOLEAN = f"L{w.BOOLEAN};"
FIELD = ("GETSTATIC", "demo/Options", "TRADES", BOOLEAN)
IDENTITY = f"demo/Options.TRADES:{BOOLEAN}"
STACK = (w.STACK, "<init>", f"(L{w.LIKE};I)V")
DEFERRED = f"L{w.DEFERRED};"


def sale(n, field):
    return [("LOAD", "1"), ("NEW", w.BASIC[0]), ("DUP",), ("INT", str(n)), ("NEW", w.STACK), ("DUP",),
            ("GETSTATIC", "demo/Items", field, DEFERRED),
            ("INVOKEVIRTUAL", w.DEFERRED, "get", "()Ljava/lang/Object;"), ("CHECKCAST", w.LIKE),
            ("INT", "2"), ("INVOKESPECIAL", *STACK), ("INT", "9"), ("INT", "3"), ("FLOAT", "0.05"),
            ("INVOKESPECIAL", *w.BASIC), w.ADD, ("POP",)]


def handler(pool="getGenericTrades", early=False):
    tail = [("LOAD", "0"), ("INVOKEVIRTUAL", w.EVENT, pool, "()Ljava/util/List;"), ("STORE", "1"),
            *sale(5, "ROOT"), *sale(2, "LEAF"), ("RETURN",)]
    branch = [("IFNE", "6"), ("RETURN",)] if early else [("IFEQ", str(4 + len(tail)))]
    return [("STATIC",), FIELD, ("INVOKEVIRTUAL", w.BOOLEAN, "get", "()Ljava/lang/Object;"),
            ("CHECKCAST", "java/lang/Boolean"), ("INVOKEVIRTUAL", "java/lang/Boolean", "booleanValue", "()Z"),
            *branch, *tail]


def survey(body):
    return dict(sha256="exact", offers=list(port_trades.survey({METHOD: body})))


class FixedSales(unittest.TestCase):
    def test_positive_config_gate_and_exact_pool(self):
        for getter, pool in w.POOLS.items():
            for early in (False, True):
                with self.subTest(getter=getter, early=early):
                    report = survey(handler(getter, early))
                    receipt = port_trades.sales_receipt(report)
                    route, = receipt["handlers"].values()
                    self.assertEqual(receipt["sha256"], "exact")
                    self.assertEqual(route["guard"], IDENTITY)
                    self.assertTrue(route["requires"])
                    self.assertEqual((route["source_pool"], route["pool"]), (getter, pool))
                    first, second = route["offers"]
                    self.assertEqual(first, dict(cost="minecraft:emerald", cost_count=5,
                                                 result_field=f"demo/Items.ROOT:{DEFERRED}",
                                                 result_count=2, max_uses=9, xp=3, price_multiplier=0.05))
                    self.assertEqual(second, first | dict(cost_count=2, result_field=f"demo/Items.LEAF:{DEFERRED}"))

    def test_decline_ambiguous_branches_and_unsupported_prices(self):
        base = handler()
        for original, replacement in (
                (base[5], ("IFNE", base[5][1])), (base[5], ("IFEQ", "5")),
                (base[7], ("INVOKEVIRTUAL", "demo/Other", base[7][2], base[7][3])),
                (base[8], ("STORE", "0")), (base[9], ("LOAD", "0")), (FIELD, ("?",)),
                (("INT", "5"), ("INT", "0")), (("INT", "3"), ("INT", "-1")),
                (("FLOAT", "0.05"), ("FLOAT", "NaN")), (("INT", "2"), ("INT", "65")),
                (("CHECKCAST", w.LIKE), ("CHECKCAST", "demo/CustomStack")), (w.ADD, ("POP",))):
            bad = base.copy()
            bad[bad.index(original)] = replacement
            with self.subTest(op=replacement):
                row, = survey(bad)["offers"]
                self.assertIn("sales_review", row)
                self.assertNotIn("fixed_sales", row)
        for splice in (
                [("LOAD", "0"), ("INVOKEVIRTUAL", w.EVENT, "getRareTrades", "()Ljava/util/List;"), ("STORE", "1")],
                [("LOAD", "1"), ("INVOKEINTERFACE", "java/util/List", "clear", "()V")]):
            cut = len(base) - 1 - len(sale(2, "LEAF"))
            bad = [*base[:cut], *splice, *base[cut:]]
            bad[5] = ("IFEQ", str(len(bad) - 2))
            self.assertIn("sales_review", survey(bad)["offers"][0])

    def test_only_exact_subscriber_can_claim_a_static_plan(self):
        hook = dict(owner=OWNER, method="sell" + DESCRIPTOR, targets=[w.EVENT], kind="subscriber")
        events = dict(port="mods/demo", hooks=[hook])
        triage = port_hooks.triage(events, port_hooks.aliases())
        events["triage"] = triage
        path = ["Trade Settings", "enable"]
        bindings = {SITE: {"config_paths": {IDENTITY: path}, "native_fields": {IDENTITY: "TRADES"}}}
        settings = {"TRADES": {"defaults": [False]}}
        result = survey(handler())
        current, = dict(port_plan.merchant_trade_plan(events, result, bindings, settings)).values()
        self.assertEqual((current["activity"], current["evidence"], current["status"]),
                         ("unknown", "unobserved", "static_only"))
        self.assertEqual(current["config"], dict(field=IDENTITY, path=path, default=False, requires=True))
        self.assertEqual(current["checks"], [])
        for phase in ("client_only", "disabled", "ambiguous"):
            triage[SITE]["activity"] = phase
            row = dict(port_plan.merchant_trade_plan(events, result, bindings, settings))[SITE]
            self.assertEqual(row["status"], "not_selected")
            self.assertNotIn("offers", row)
        triage[SITE]["activity"] = "unknown"
        for hook_set in ([hook, hook], [{**hook, "method": "other" + DESCRIPTOR}], [{**hook, "kind": "listener"}]):
            events["hooks"] = hook_set
            row = dict(port_plan.merchant_trade_plan(events, result, bindings, settings))[SITE]
            self.assertEqual(row["status"], "review")
            self.assertNotIn("offers", row)
        events["hooks"] = [hook]
        control = dict(port_plan.merchant_trade_plan(events, result, {}, {}))[SITE]
        self.assertEqual(control["config"], dict(field=IDENTITY, requires=True))
        self.assertNotIn("path", control["config"])


    def test_villager_gate_does_not_lower_offers(self):
        event, = set(port_trades.GUARDED_EVENTS) - {w.EVENT}
        descriptor = f"(L{event};)V"
        method = OWNER, "buy", descriptor
        body = [*handler()[:5], ("IFEQ", "8"), ("LOAD", "0"),
                ("INVOKEVIRTUAL", event, "getType", f"()L{port_trades.PROFESSION};"),
                ("POP",), ("RETURN",)]
        row, = port_trades.survey({method: body})
        self.assertEqual(row["config_guard"], dict(field=IDENTITY, requires=True))
        self.assertNotIn("fixed_sales", row)
        hook = dict(owner=OWNER, method="buy" + descriptor, targets=[event], kind="subscriber")
        events = dict(port="mods/demo", hooks=[hook])
        events["triage"] = port_hooks.triage(events, port_hooks.aliases())
        plan, = dict(port_plan.merchant_trade_plan(events, {"offers": [row]}, {}, {})).values()
        self.assertEqual(plan["offer_status"], "review")
        self.assertNotIn("offers", plan)
        bad = list(body)
        bad[5] = ("IFEQ", "6")
        unproven, = port_trades.survey({method: bad})
        self.assertIn("guard_review", unproven)
        self.assertNotIn("config_guard", unproven)
