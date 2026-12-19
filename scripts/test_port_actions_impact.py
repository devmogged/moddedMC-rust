"""An update suggests only current and non-stale check references."""

import unittest

import port_actions


class ImpactSuggestionTest(unittest.TestCase):
    def test_stale_and_removed_bindings_do_not_erase_affected_handler_history(self):
        owner = "demo/Updated"

        def hook(method):
            return dict(owner=owner, method=method, kind="subscriber", client_only=False)

        valid, stale, retired, unbound = map(hook, ("use(I)V", "use()V", "removed()V", "unbound()V"))
        keep, outdated, gone, review = map(port_actions.key, (valid, stale, retired, unbound))
        row = dict(hooks=[valid, stale, unbound], links={}, review=[], nested=[],
                   changes={"added": [], "removed": [retired]}, stale=[outdated + ": missing mechanic"],
                   actions={keep: {"scenarios": ["valid-survival"], "client": ["valid-client"]},
                            outdated: {"scenarios": ["stale-survival"], "client": ["stale-client"]},
                            gone: {"scenarios": ["retired-survival"], "client": ["retired-client"]}})
        old = dict(hooks=[valid, stale, retired, unbound], links={}, review=[], nested=[])
        impact = port_actions.impact(row, old, {owner + ".class": {"status": "metadata"}})
        self.assertEqual(impact["scenarios"], ["valid-survival"])
        self.assertEqual(impact["client"], ["valid-client"])
        self.assertEqual({h["handler"] for h in impact["handlers"]}, {keep, outdated, gone, review})
        self.assertEqual({h["handler"]: h["reason"] for h in impact["skipped_checks"]},
                         {outdated: "stale binding", gone: "handler no longer present"})
