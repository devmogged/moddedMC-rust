"""Factory planning cannot turn unresolved or stale callback notes into live evidence."""

import unittest

import port_actions
import port_hooks
import port_plan


class FactoryTriageTest(unittest.TestCase):
    def setUp(self):
        self.mapping = port_hooks.aliases()
        self.target = next(target for target, item in self.mapping.items()
                           if item.get("candidate") == "moddedmc:state_landing.set")
        self.candidate = self.mapping[self.target]["candidate"]
        self.hook = dict(owner="demo/SoftBlock", method="fallOn()V", kind="override",
                         targets=[self.target], client_only=False)
        self.site = port_actions.key(self.hook)
        self.action = dict(review="candidate fall scenario", scenarios=["demo-fall"],
                           mechanic={"heading": "Blocks", "label": "Review landings", "line": 10})

    def check(self, hooks, *, action=True, stale=False, module=None):
        events = dict(hooks=hooks, actions={self.site: self.action} if action else {},
                      modules={self.hook["owner"]: module} if module else {})
        if stale:
            events["stale"] = [self.site + ": missing scenario"]
        events["triage"] = port_hooks.triage(events, self.mapping)
        row = dict(family="factory", sources={"demo:foam": self.hook["owner"] + ".class"})
        port_plan.factory_checks([row], events)
        return row["checks"]["demo:foam"]

    def test_exact_link_exposes_source_activity_and_separate_module_default(self):
        result = self.check([self.hook], module={"enabledByDefault": False})
        self.assertEqual(result["status"], "linked")
        self.assertEqual(result["evidence"], "linked")
        self.assertEqual(result["activity"], "unknown")
        self.assertEqual(result["module_default"], "disabled")
        self.assertEqual(result["sdk"], [self.candidate])
        self.assertEqual(result["scenarios"], ["demo-fall"])

    def test_stale_does_not_export_scenario_or_mechanic_as_a_valid_link(self):
        result = self.check([self.hook], stale=True)
        self.assertEqual(result["status"], "stale")
        self.assertEqual(result["evidence"], "stale")
        self.assertNotIn("scenarios", result)
        self.assertNotIn("mechanic", result)

    def test_class_and_method_ambiguity_do_not_promote_a_single_known_alias(self):
        partial = dict(self.hook, targets=[self.target, "other/Unknown.fallOn()V"])
        same_site_listener = dict(self.hook, kind="listener")
        for hooks in ([partial], [self.hook, same_site_listener],
                      [self.hook, dict(self.hook, method="other()V")]):
            with self.subTest(hooks=hooks):
                self.assertEqual(self.check(hooks)["status"], "ambiguous")

    def test_disabled_client_only_and_unobserved_are_distinct(self):
        self.assertEqual(self.check([dict(self.hook, phase="play")], module={"enabledByDefault": False})["status"],
                         "disabled")
        self.assertEqual(self.check([dict(self.hook, client_only=True)])["status"], "client_only")
        prospective = self.check([self.hook], action=False)
        self.assertEqual(prospective["status"], "unlinked")
        self.assertEqual(prospective["evidence"], "unobserved")
        self.assertEqual(prospective["sdk"], [self.candidate])
        self.assertNotIn("scenarios", prospective)
        self.assertEqual(self.check([])["status"], "unobserved")

    def test_disabled_and_client_activity_do_not_hide_ambiguous_sdk_evidence(self):
        disabled = dict(self.hook, phase="play", targets=[self.target, "other/Unknown.fallOn()V"])
        client = dict(self.hook, client_only=True)
        for state, hooks, module in (
                ("disabled", [disabled], {"enabledByDefault": False}),
                ("client_only", [client, dict(client, kind="listener")], None)):
            with self.subTest(activity=state):
                result = self.check(hooks, module=module)
                self.assertEqual(result["status"], state)
                self.assertEqual(result["activity"], state)
                self.assertEqual(result["sdk_review"], "ambiguous")
                self.assertEqual(result["sdk"], [])
                self.assertNotIn("scenarios", result)
                self.assertNotIn("mechanic", result)
