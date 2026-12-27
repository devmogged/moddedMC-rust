"""Offline mechanic evidence from synthetic releases. Never load the fixture classes."""

import json
from types import SimpleNamespace
from unittest.mock import patch
import zipfile

import port_hooks
import port_slice
from port_context import focus
from port_jar import Release
from port_test_fixture import JavaFixture


class SliceTest(JavaFixture):
    def release(self, source):
        self.compile_fixture({"demo/Test": source})
        self.jar = self.root / "release.jar"
        with zipfile.ZipFile(self.jar, "w") as archive:
            for path in sorted(self.root.rglob("*.class")):
                archive.write(path, path.relative_to(self.root).as_posix())

    def inspect(self, method="tick", *, topic="", callers=False, limit=5, offset=0):
        args = SimpleNamespace(owner="Test", method=method, topic=topic, callers=callers, limit=limit, offset=offset)
        return port_slice.evidence(self.root, self.jar, focus(topic), [], None, args)

    def test_callers_share_one_verified_archive_and_prioritize_other_state_writers(self):
        self.release("""
            class Test {
                static { if (System.nanoTime() != 0) throw new Error("never load this class"); }
                static int BASE = 10;
                int cooldown;
                void tick() { if (cooldown < BASE) cooldown++; }
                void reset() { cooldown = 0; }
                void update() { tick(); }
            }""")
        default, = port_hooks.scan([dict(port=str(self.root), jar=str(self.jar))], trace={0})
        self.assertNotIn("members", default)
        with patch.object(Release, "members", side_effect=AssertionError("duplicate release pass")), \
                patch.object(port_hooks, "scan", wraps=port_hooks.scan) as scan:
            data = self.inspect(callers=True, limit=1)
        scan.assert_called_once()
        self.assertEqual(data["sha256"], default["sha256"])
        self.assertNotIn("members", data)
        self.assertEqual(data["graph"]["callers"], ["demo/Test.update()V"])
        self.assertEqual(data["graph"]["field_writers"], [("demo/Test.cooldown:I", "demo/Test.reset()V")])
        self.assertEqual(data["graph"]["field_writer_count"], 3)
        self.assertNotIn("never load this class", json.dumps(data))
        with zipfile.ZipFile(self.jar, "a") as archive:
            archive.writestr("../outside", "ignored")
        with self.assertRaisesRegex(ValueError, "invalid release member path"):
            self.inspect(callers=True)

    def test_trace_does_not_authorize_changed_class_bytes(self):
        self.release("class Test { void tick() {} }")
        row, = port_hooks.scan([dict(port=str(self.root), jar=str(self.jar))], trace={0}, include_members=True)
        with zipfile.ZipFile(self.jar, "w") as archive:
            archive.writestr("demo/Test.class", b"changed")
        with patch.object(port_hooks, "scan", return_value=[row]), self.assertRaisesRegex(ValueError, "release changed"):
            self.inspect(callers=True)

    def test_shared_overloads_cycle_and_deferred_callback_are_distinct(self):
        self.release("""
            class Test {
                int balance;
                void tick() { pay(2); Runnable later = this::refund; later.run(); }
                private void pay(int n) { if (n > 0) { Debit.take(this, n); retry(n - 1); } }
                private void pay(String unused) { throw new Error(); }
                private void retry(int n) { pay(n); }
                void refund() { Debit.take(this, -1); }
            }
            class Debit {
                static void take(Test owner, int count) { owner.balance -= count; }
            }""")
        with patch.object(port_hooks, "scan", side_effect=AssertionError("unexpected whole-release trace")):
            work = self.inspect()["work"]
        rows = {row["site"]: row for row in work["helpers_first"]}
        self.assertEqual(len(rows), 4)
        debit = rows["demo/Debit.take(Ldemo/Test;I)V"]
        refund = rows["demo/Test.refund()V"]
        pay = rows["demo/Test.pay(I)V"]
        retry = rows["demo/Test.retry(I)V"]
        self.assertLess(debit["id"], min(refund["id"], pay["id"]))
        self.assertIn(debit["id"], pay["needs"])
        self.assertEqual(refund["needs"], [debit["id"]])
        self.assertTrue(refund["via"].startswith("LAMBDA"))
        self.assertEqual(pay["via"], "private")
        self.assertTrue(pay["cycle"] and retry["cycle"])
        self.assertEqual(work["cycle_methods"], 2)
        self.assertEqual(retry["caller"], pay["id"])

    def test_unavailable_override_stops_super_lookup_and_trace_is_reference_only(self):
        self.release("""
            class Base {
                void inherited() { wrong(); }
                void wrong() {}
                void apply() { wrong(); }
            }
            class Test extends Base {
                void tick() { apply(); inherited(); }
                @Override void apply() { try { charge(); } catch (RuntimeException ignored) {} }
                private void charge() {}
            }""")
        data = self.inspect()
        rows = {row["site"]: row for row in data["work"]["helpers_first"]}
        self.assertTrue(rows["demo/Test.apply()V"]["unavailable"])
        self.assertEqual(rows["demo/Test.apply()V"]["via"], "INVOKEVIRTUAL")
        self.assertEqual(rows["demo/Base.inherited()V"]["symbolic_owner"], "demo/Test")
        self.assertNotIn("demo/Base.apply()V", rows)
        self.assertNotIn("demo/Test.charge()V", rows)
        traced = self.inspect("apply", callers=True)
        self.assertIn("unavailable", traced["method"])
        charge, = traced["work"]["helpers_first"]
        self.assertEqual((charge["site"], charge["via"]), ("demo/Test.charge()V", "reference"))
        self.assertNotIn("at", charge)
        self.assertEqual(traced["graph"]["callers"], ["demo/Test.tick()V"])

    def test_landmarks_index_real_stores_discarded_results_and_switches_without_strings(self):
        self.release("""
            class Test {
                int fuel;
                static int total;
                int[] slots;
                java.util.List<String> items;
                void tick() {
                    if (fuel < 3) return;
                    switch (fuel) {
                        case 4: slots[0] = fuel; break;
                        case 300: total++; break;
                        default: items.add("archive_token_to_elide");
                    }
                    fuel--;
                }
            }""")
        method = self.inspect()["method"]
        self.assertEqual(method["write_count"], 3)
        self.assertEqual(set(method["writes"].values()),
                         {"Test.fuel after Test.fuel INT 1 ISUB", "Test.total after Test.total INT 1 IADD",
                          "IASTORE after Test.fuel"})
        self.assertIn("List.add", method["effect_candidates"].values())
        self.assertTrue(any("SWITCH default" in s for s in method["branches"].values()))
        self.assertTrue(any("after Test.fuel INT 3" in s for s in method["branches"].values()))
        offset = max(method["writes"])
        tail = self.inspect(offset=offset)["method"]
        self.assertEqual(tail["window"][0], [offset, "PUTFIELD demo/Test fuel I"])
        self.assertEqual(method["branches"], tail["branches"])
        self.assertNotIn("archive_token_to_elide", json.dumps([method, tail]))

    def test_limits_and_versioned_helpers_do_not_become_negative_evidence(self):
        self.release("""
            class Test {
                void tick() { alpha(); beta(); Other.delta(); }
                void alpha() { beta(); }
                void beta() { gamma(); }
                void gamma() {}
            }
            class Other { static void delta() {} }""")
        with patch.object(port_slice, "MAX_METHODS", 3):
            bounded = self.inspect(limit=1)["work"]
        self.assertIn("methods", bounded["limits"])
        self.assertTrue(bounded["truncated"])
        self.assertEqual((bounded["helper_count"], bounded["omitted"]), (2, 1))
        with zipfile.ZipFile(self.jar, "a") as archive:
            archive.writestr("META-INF/MANIFEST.MF", "Manifest-Version: 1.0\nMulti-Release: true\n\n")
            archive.write(self.root / "demo/Other.class", "META-INF/versions/25/demo/Other.class")
        skipped = self.inspect(callers=True)["work"]
        self.assertEqual(skipped["versioned_or_oversized"], ["demo/Other"])
        self.assertEqual(skipped["unresolved_count"], 1)
        self.assertNotIn("demo/Other.delta()V", json.dumps(skipped))

    def test_search_prefers_the_whole_topic_but_preserves_explicit_bindings(self):
        self.release("""
            class PoweredMillBlockEntity {
                int left;
                void tick() { if (left > 0) left--; }
                int getPoweredMill() { return left; }
            }
            class PoweredBlock { boolean isPowered() { return false; } }
            class PoweredMillModel { void draw() {} }
        """)
        args = SimpleNamespace(owner=None, method=None, callers=False, limit=3, offset=0)
        tokens = {"powered": 4, "mill": 4}
        report = port_slice.evidence(self.root, self.jar, tokens, [], None, args)
        first = report["methods"][0]
        self.assertEqual(first["site"], "demo/PoweredMillBlockEntity.tick()V")
        self.assertEqual((first["write_count"], first["branch_count"]), (1, 1))
        linked = ["demo/PoweredBlock.isPowered()Z"]
        report = port_slice.evidence(self.root, self.jar, tokens, linked, None, args)
        self.assertEqual(report["methods"][0]["site"], linked[0])

    def test_topic_and_offset_reach_a_late_call_without_raising_the_budget(self):
        self.release("""
            class Test {
                int ticks;
                void tick() {
                    early(); other(); before();
                    ticks++; ticks++; ticks++; ticks++; ticks++;
                    if (ticks == 80) fireProjectile();
                }
                void early() {}
                void other() {}
                void before() {}
                void fireProjectile() { ticks = 0; }
            }""")
        with patch.object(port_slice, "MAX_METHODS", 3):
            default = self.inspect(limit=1)
            pinpoint = self.inspect(topic="fire projectile", limit=1)
            pc, = pinpoint["method"]["topic_sites"]
            self.assertGreater(pc, port_slice.OP_WINDOW)
            self.assertEqual(default["method"]["window"], pinpoint["method"]["window"])
            self.assertNotIn("fireProjectile", json.dumps(default["work"]))
            nearby = self.inspect(offset=pc, limit=1)
        self.assertIn("fireProjectile", nearby["method"]["window"][0][1])
        for data in (pinpoint, nearby):
            helper, = data["work"]["helpers_first"]
            self.assertEqual((helper["site"], helper["at"]), ("demo/Test.fireProjectile()V", pc))
            self.assertIn("methods", data["work"]["limits"])
            self.assertIn("Test.ticks INT 80", next(iter(data["method"]["branches"].values())))
