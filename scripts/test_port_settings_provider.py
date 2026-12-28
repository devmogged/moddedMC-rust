"""Provider settings are inert inputs, not class paths or executable factories."""

from copy import deepcopy
import hashlib
import json
import zipfile

import port_modules
import port_plan
import port_settings
import port_settings_provider as provider
from port_test_fixture import JavaFixture

SPEC = """
public class ModConfigSpec {
    public static class DoubleValue {}
    public static class IntValue {}
    public static class BooleanValue {}
    public static class ConfigValue<T> {}
    public static class Builder {
        public Builder comment(String s) { return this; }
        public Builder push(String s) { return this; }
        public Builder pop() { return this; }
        public DoubleValue defineInRange(String key, double value, double min, double max) { throw new AssertionError(); }
        public <T> ConfigValue<T> defineList(String key, java.util.function.Supplier<java.util.List<? extends String>> defaults,
                                              java.util.function.Supplier<String> sample,
                                              java.util.function.Predicate<Object> validator) { throw new AssertionError(); }
        public BooleanValue define(String key, boolean value) { throw new AssertionError(); }
        public IntValue defineInRange(String key, int value, int min, int max) { throw new AssertionError(); }
    }
}"""

CLIENT = """
import net.neoforged.neoforge.common.ModConfigSpec.*;
class Client {
    final Base manual;
    final Multi automatic;
    Client(Builder b) {
        manual = Base.create(b, "Manual", "manual");
        automatic = new Multi(b, "Automatic", "automatic");
    }
}
class Base {
    final DoubleValue factor;
    Base(Builder b, String label, String path) {
        b.comment(label + " settings").push(path);
        factor = b.comment("rate").defineInRange("rate", 1.5, 0.25, 4.0);
    }
    static Base create(Builder b, String label, String path) {
        Base value = new Base(b, label, path);
        b.pop();
        return value;
    }
}
class Multi extends Base {
    final IntValue cells;
    Multi(Builder b, String label, String path) {
        super(b, label, path);
        cells = b.defineInRange("cells", 6, 1, 12);
        b.pop();
    }
}
"""


MIXED = """
import net.neoforged.neoforge.common.ModConfigSpec.*;
class Client {
    final Layout small;
    final Layout large;
    Client(Builder b) {
        small = new Layout(b, "Small", "small", 6, 2);
        large = new Layout(b, "Large", "large", 12, 3);
    }
}
class Layout {
    final IntValue count;
    final IntValue width;
    final IntValue delay;
    Layout(Builder b, String label, String path, int slots, int cooldown) {
        b.comment(label + " settings").push(path);
        count = b.defineInRange("size", slots, 1, 16);
        width = b.defineInRange("columns", 4, 1, 6);
        delay = b.defineInRange("ticks", cooldown, 1, 8);
        b.pop();
    }
}
"""


INHERITED = """
import net.neoforged.neoforge.common.ModConfigSpec.*;
class Client {
    final Controls quick;
    final Controls careful;
    Client(Builder b) {
        quick = new Controls(b, "Quick", "quick", 8, 3);
        careful = new Controls(b, "Careful", "careful", 4, 1);
    }
}
class Count {
    final IntValue count;
    Count(Builder b, String label, String path, int n) {
        b.push(path);
        count = b.comment(label + " items").defineInRange("items", n, 1, 9);
    }
}
class Controls extends Count {
    final IntValue delay;
    final BooleanValue repeat;
    Controls(Builder b, String label, String path, int n, int ticks) {
        super(b, label, path, n);
        delay = b.defineInRange("delay", ticks, 1, 5);
        repeat = b.comment("Autoplay").define("repeat", false);
        b.pop();
    }
}
"""


LISTS = """
import java.util.List;
import net.neoforged.neoforge.common.ModConfigSpec.*;
class Client {
    final Pattern pattern;
    Client(Builder b) {
        pattern = new Pattern(b, "Pattern", "pattern", 3);
    }
}
class Pattern {
    private List<String> cached = null;
    final IntValue count;
    final ConfigValue<List<? extends String>> rows;
    final ConfigValue<List<String>> empty;
    Pattern(Builder b, String label, String path, int n) {
        b.push(path);
        count = b.defineInRange("count", n, 1, 4);
        rows = b.defineList("rows", () -> List.of("Ab", "11/01"), () -> "example", o -> o instanceof String);
        empty = b.defineList("empty", List::of, () -> "other", o -> o instanceof String);
        b.pop();
    }
}
"""


class LibrarySettingsTest(JavaFixture):
    def lists(self, source=LISTS):
        _, lib, policy, report = self.releases(source)
        policy["provider"]["groups"] = {
            "demo/Pattern": dict(fields=["pattern"],
                                 parameters=[["count", "u8", 1, 4], ["rows", "strings"], ["empty", "strings"]])}
        proof = provider.capture(lib, report["owners"]["demo/Client"], policy["provider"])
        return report, policy, proof

    def test_fresh_list_constructor_is_empty_without_promoting_the_example(self):
        owner = "example/InventoryConfig"
        get = ("LAMBDA", "get", "()" + provider.SUPPLIER)
        sample = get + ("STATIC", owner, "sample", "()" + provider.STRING)
        valid = ("LAMBDA", "test", "()" + provider.PREDICATE, "STATIC", owner, "valid",
                 "(Ljava/lang/Object;)Z")
        empty = get + ("CONSTRUCTOR", "java/util/ArrayList", "<init>", "()V")
        methods = {sample[4:]: [("STATIC",), ("STRING", "minecraft:stone"), ("ARETURN",)]}
        self.assertEqual(provider.supplied_strings(methods, owner, empty, sample, valid), [])
        with self.assertRaises(ValueError):
            provider.supplied_strings(methods, owner, empty[:-1] + ("(I)V",), sample, valid)

    def test_direct_configs_generate_ids_and_tags_from_actual_default(self):
        spec = SPEC.replace("public BooleanValue define(", """
          public <T> ConfigValue<T> defineList(String key, java.util.List<String> defaults,
                                              java.util.function.Predicate<Object> validator) {
              throw new AssertionError();
          }
          public <T> ConfigValue<T> defineListAllowEmpty(String key,
                                              java.util.function.Supplier<java.util.List<? extends String>> defaults,
                                              java.util.function.Supplier<String> sample,
                                              java.util.function.Predicate<Object> validator) {
              throw new AssertionError();
          }
          public BooleanValue define(
        """)
        source = """
          import net.neoforged.neoforge.common.ModConfigSpec.*;
          import java.util.*;
          class InventoryConfig {
              final ConfigValue<List<String>> blockedItems;
              final ConfigValue<List<String>> blockedCrops;
              InventoryConfig(Builder builder) {
                  blockedItems = builder.comment("ignored example label").defineListAllowEmpty(
                      "blockedItems", ArrayList::new, () -> "minecraft:hopper", v -> v instanceof String);
                  blockedCrops = builder.defineList("farmer.crop_blacklist",
                      Arrays.asList("minecraft:wheat", "#demo:protected_crop"), Objects::nonNull);
              }
          }
        """
        self.compile_fixture({"net/neoforged/neoforge/common/ModConfigSpec": spec,
                              "demo/InventoryConfig": source})
        with zipfile.ZipFile(self.root / "direct.jar", "w") as jar:
            for p in self.root.rglob("*.class"):
                jar.write(p, p.relative_to(self.root).as_posix())
        policy = {"owner": "demo/InventoryConfig", "startup_id_lists": {
            "blocked_items": {"field": "blockedItems", "key": "blockedItems", "kind": "id"},
            "blocked_crops": {"field": "blockedCrops", "key": "farmer.crop_blacklist", "kind": "id_or_tag"},
        }}
        chosen = port_settings.select(port_settings.scan(self.root / "direct.jar"), policy)
        self.assertEqual(chosen["blocked_items"]["defaults"], [[]])
        self.assertEqual(chosen["blocked_crops"]["defaults"], [["minecraft:wheat", "#demo:protected_crop"]])
        self.assertIn(b'BLOCKED_CROPS: &[&str] = &["minecraft:wheat", "#demo:protected_crop"];',
                      port_settings.module(chosen))
        mismatch = deepcopy(policy)
        mismatch["startup_id_lists"]["blocked_crops"]["kind"] = "id"
        with self.assertRaises(ValueError):
            port_settings.select(port_settings.scan(self.root / "direct.jar"), mismatch)

    def test_typed_list_suppliers_preserve_case_and_do_not_import_examples(self):
        report, policy, proof = self.lists()
        selected = port_settings.select(report, policy, proof=proof)
        self.assertEqual(selected["pattern"]["defaults"], [3, ["Ab", "11/01"], []])
        self.assertEqual(selected["pattern"]["types"], ["u8", "&[&str]", "&[&str]"])
        self.assertIn(b'(3, &["Ab", "11/01"], &[]);', port_settings.module(selected))
        changed = deepcopy(selected)
        changed["pattern"]["defaults"][1].append("new")
        with self.assertRaises(ValueError):
            port_settings.check_update(selected, changed)
        for bad in ("single", ['"quoted"'], [True], ["abc"] * 11, ["line\nbreak"]):
            corrupt = deepcopy(proof)
            corrupt["groups"]["demo/Pattern"]["values"][1][3] = bad
            with self.subTest(bad=bad), self.assertRaises(ValueError):
                port_settings.select(report, policy, proof=corrupt)

    def test_lists_refuse_erased_types_captures_and_nonliteral_suppliers(self):
        for old, new in (("ConfigValue<List<String>> empty", "ConfigValue<List<Integer>> empty"),
                         ("List::of", "java.util.Collections::emptyList"),
                         ("() -> List.of(\"Ab\", \"11/01\")", "() -> List.of(path)"),
                         ('"Ab", "11/01"', 'System.getProperty("example")'),
                         ('"Ab", "11/01"', '"contains spaces"'),
                         ("cached = null", "cached = List.of()"),
                         ("() -> \"example\"", "() -> label"),
                         ("o -> o instanceof String", "o -> o == label")):
            with self.subTest(old=old, new=new), self.assertRaises(ValueError):
                report, policy, proof = self.lists(LISTS.replace(old, new))
                port_settings.select(report, policy, proof=proof)

    def inherited(self, source=INHERITED):
        _, lib, rules, report = self.releases(source)
        rules["provider"]["groups"] = {
            "demo/Controls": dict(fields=["quick", "careful"],
                                  parameters=[["items", "usize", 1, 9], ["delay", "u8", 1, 5], ["repeat", "bool"]])}
        proof = provider.capture(lib, report["owners"]["demo/Client"], rules["provider"])
        return report, rules, proof

    def test_parent_uses_an_integer_prefix_and_child_owns_a_literal_boolean(self):
        report, rules, proof = self.inherited()
        selected = port_settings.select(report, rules, proof=proof)
        self.assertEqual(selected["quick"]["defaults"], [8, 3, False])
        self.assertEqual(selected["careful"]["defaults"], [4, 1, False])
        self.assertEqual([p["owner"] for p in selected["quick"]["parameters"]],
                         ["demo/Count", "demo/Controls", "demo/Controls"])
        self.assertIn(b"const QUICK: (usize, u8, bool) = (8, 3, false);", port_settings.module(selected))
        for col, value in ((3, 1), (3, "false"), (3, None), (4, 0), (5, 1)):
            bad = deepcopy(proof)
            bad["groups"]["demo/Controls"]["values"][-1][col] = value
            with self.subTest(col=col, value=value), self.assertRaises(ValueError):
                port_settings.select(report, rules, proof=bad)

    def test_inherited_arguments_and_boolean_defaults_cannot_be_computed_or_reordered(self):
        for old, new in (("super(b, label, path, n)", "super(b, label, path, ticks)"),
                         ("super(b, label, path, n)", "super(b, label, path, 4)"),
                         ('label + " items"', 'path + " items"'),
                         ('"delay", ticks,', '"delay", n,'),
                         ('"repeat", false', '"repeat", Boolean.getBoolean(path)'),
                         ('"repeat", false', '"items", true'),
                         ("final BooleanValue repeat", "BooleanValue repeat")):
            with self.subTest(old=old, new=new), self.assertRaises(ValueError):
                report, rules, proof = self.inherited(INHERITED.replace(old, new))
                port_settings.select(report, rules, proof=proof)

    def mixed(self, source=MIXED):
        app, lib, policy, report = self.releases(source)
        policy["provider"]["groups"] = {
            "demo/Layout": dict(fields=["small", "large"],
                                parameters=[["size", "usize", 1, 16], ["columns", "u8", 1, 6],
                                            ["ticks", "u8", 1, 8]])}
        proof = provider.capture(lib, report["owners"]["demo/Client"], policy["provider"])
        return app, policy, report, proof

    def test_provider_mixes_forwarded_and_local_defaults_without_conflating_callers(self):
        app, policy, report, proof = self.mixed()
        selected = port_settings.select(report, policy, proof=proof)
        self.assertEqual(selected["small"]["defaults"], [6, 4, 2])
        self.assertEqual(selected["large"]["defaults"], [12, 4, 3])
        self.assertEqual([v[3] for v in proof["groups"]["demo/Layout"]["values"]],
                         [{"argument": 0}, 4, {"argument": 1}])
        self.assertEqual(selected["small"]["parameters"][0]["field"], "count")
        port = self.root / "native"
        (port / "src").mkdir(parents=True)
        (port / "Cargo.toml").write_text('[package]\nname="demo"\n')
        (port / "settings-rules.json").write_text(json.dumps(policy))
        (port / provider.RECEIPT).write_bytes(provider.encode(proof))
        (port / port_settings.OUTPUT).write_bytes(port_settings.module(selected))
        entry = dict(port=str(port), jar=str(app), sha256=hashlib.sha256(app.read_bytes()).hexdigest())
        self.assertEqual(next(port_plan.generated(entry, {}))["source"]["provider"], selected)

    def test_mixed_provider_rejects_repeated_or_substituted_arguments_and_bad_ranges(self):
        _, policy, report, proof = self.mixed()
        for changed in ({"argument": True}, {"argument": -1}, {"argument": 1}, {"argument": 2},
                        {"argument": 0, "extra": 1}, 7):
            bad = deepcopy(proof)
            bad["groups"]["demo/Layout"]["values"][0][3] = changed
            with self.subTest(changed=changed), self.assertRaises(ValueError):
                port_settings.select(report, policy, proof=bad)
        for old, new in (('"large", 12, 3', '"large", 17, 3'),
                         ('"ticks", cooldown,', '"ticks", slots,'),
                         ('"ticks", cooldown,', '"ticks", 3,'),
                         ('"size", slots,', '"size", slots + 1,'),
                         ('"size", slots,', '"size", cooldown,')):
            with self.subTest(old=old, new=new), self.assertRaises(ValueError):
                _, p, r, receipt = self.mixed(MIXED.replace(old, new))
                port_settings.select(r, p, proof=receipt)

    def releases(self, source=CLIENT):
        self.compile_fixture({port_settings.SPECS[0]: SPEC, "demo/Client": source})
        app, lib = self.root / "app.jar", self.root / "library.jar"
        with zipfile.ZipFile(app, "w") as consumer, zipfile.ZipFile(lib, "w") as dependency:
            consumer.writestr("fabric.mod.json", '{"id":"demo"}')
            for path in (self.root / "demo").glob("*.class"):
                target = consumer if path.stem == "Client" else dependency
                target.write(path, path.relative_to(self.root))
        factor = ["rate", "f64", 0.25, 4.0]
        rules = dict(owner="demo/Client", provider=dict(sha256=hashlib.sha256(lib.read_bytes()).hexdigest(), groups={
            "demo/Base": dict(fields=["manual"], parameters=[factor]),
            "demo/Multi": dict(fields=["automatic"], parameters=[factor, ["cells", "usize", 1, 12]]),
        }))
        report = port_settings.scan(app)
        return app, lib, rules, report

    def test_reproduce_inherited_literals_and_lock_provider_evidence(self):
        app, lib, rules, report = self.releases()
        row = report["owners"]["demo/Client"]
        self.assertIn("requires settings provider", row["review"]["manual"]["reason"])
        with self.assertRaises(ValueError):
            port_settings.select(report, rules)
        proof = provider.capture(lib, row, rules["provider"])
        selected = port_settings.select(report, rules, proof=proof)
        self.assertIn("manual", port_settings.drafts(report)["review"]["demo/Client"])
        self.assertNotIn("manual", port_settings.drafts(report, rules)["review"].get("demo/Client", {}))
        self.assertEqual(selected["manual"]["defaults"], [1.5])
        self.assertEqual(selected["automatic"]["defaults"], [1.5, 6])
        self.assertEqual(selected["automatic"]["parameters"][0]["field"], "factor")
        self.assertIn(b"const AUTOMATIC: (f64, usize) = (1.5, 6);", port_settings.module(selected))
        port = self.root / "native"
        (port / "src").mkdir(parents=True)
        (port / "Cargo.toml").write_text('[package]\nname="demo"\n')
        (port / "settings-rules.json").write_text(json.dumps(rules))
        receipt = port / provider.RECEIPT
        receipt.write_bytes(provider.encode(proof))
        (port / port_settings.OUTPUT).write_bytes(port_settings.module(selected))
        rows = [dict(port=str(port), jar=str(app))]
        port_modules.refresh(rows, ["settings"], write=True, explicit=True)
        entry = dict(rows[0], sha256=hashlib.sha256(app.read_bytes()).hexdigest())
        plan = next(port_plan.generated(entry, {}))
        self.assertEqual(plan["status"], "matches")
        self.assertEqual(plan["source"]["review"], {})
        self.assertEqual(plan["source"]["provider"], selected)
        self.assertEqual(plan["source"]["provider_sha256"], proof["sha256"])
        lock = port_modules.read_lock(port)
        self.assertIn(provider.RECEIPT, lock["modules"]["settings"]["rules"])
        self.assertEqual(port_modules.refresh(rows)[0]["changes"], [])
        receipt.write_bytes(provider.encode(proof) + b" ")
        with self.assertRaisesRegex(ValueError, "policy or generator changed"):
            port_modules.refresh(rows, write=True, explicit=True)
        self.assertEqual(port_modules.read_lock(port), lock)

    def test_retained_json_direct_scalar_preserves_exact_provider_sibling(self):
        from unittest.mock import patch
        from test_port_fast_tooling import PackModTests

        def exercise(root):
            with patch.object(self, "root", root):
                self._exercise_retained_json_direct_scalar_preserves_exact_provider_sibling()

        PackModTests()._with_isolated_git_fixture(exercise)

    def _exercise_retained_json_direct_scalar_preserves_exact_provider_sibling(self):
        import subprocess
        from unittest.mock import patch

        source = CLIENT.replace("    final Base manual;", "    final BooleanValue enabled;\n    final Base manual;").replace(
            '        manual = Base.create(b, "Manual", "manual");',
            '        enabled = b.define("enabled", true);\n        manual = Base.create(b, "Manual", "manual");')
        app, lib, prior, report = self.releases(source)
        prior["values"] = {"enabled": ["bool"]}
        proof = provider.capture(lib, report["owners"]["demo/Client"], prior["provider"])
        chosen = port_settings.select(report, prior, proof=proof)
        old = port_settings.module_for_policy(chosen, prior)
        group = dict(name="Direct", mode="value_strict", copy=True, deny_unknown=False,
                     fields=[dict(key="enabled", source="enabled")])
        reviewed = dict(prior, json_groups=[group])
        self.assertEqual(port_settings.select(report, reviewed, proof=proof), chosen)
        expected = port_settings.module_for_policy(chosen, reviewed)
        self.assertTrue(expected.startswith(old))
        self.assertEqual(port_settings.render_locked_json_groups(old, prior, reviewed), expected)
        with self.assertRaisesRegex(ValueError, "direct scalar"):
            port_settings.render_locked_json_groups(old, prior, dict(prior, json_groups=[
                dict(group, fields=[dict(key="cells", source="automatic", parameter="cells")])]))

        root = (self.root / "retained_provider").resolve()
        root.mkdir()
        port = root / "mods" / "demo"
        (port / "src").mkdir(parents=True)
        (port / "Cargo.toml").write_text('[package]\nname="demo"\n', encoding="utf-8")
        rule = port / "settings-rules.json"
        rule.write_text(json.dumps(prior), encoding="utf-8")
        receipt = port / provider.RECEIPT
        raw_receipt = provider.encode(proof)
        receipt.write_bytes(raw_receipt)
        output = port / port_settings.OUTPUT
        output.write_bytes(old)
        entry = {"port": str(port), "jar": str(app)}

        def git(*args):
            return subprocess.check_output(["git", "-C", str(root), *args], text=True).strip()

        git("init", "-q")
        with patch.object(port_modules, "ROOT", root):
            port_modules.refresh([entry], ["settings"], write=True, explicit=True)
            lock = port / port_modules.LOCK
            locked = lock.read_bytes()
            provider_digest = json.loads(locked)["modules"]["settings"]["rules"][provider.RECEIPT]
            self.assertEqual(provider_digest, hashlib.sha256(raw_receipt).hexdigest())
            git("add", "mods")
            git("-c", "user.name=Test", "-c", "user.email=test@example.invalid", "commit", "-qm", "protected prior")
            revision = git("rev-parse", "HEAD")
            git("update-ref", "refs/remotes/origin/main", revision)
            rule.write_text(json.dumps(reviewed), encoding="utf-8")
            git("add", "mods")
            git("-c", "user.name=Test", "-c", "user.email=test@example.invalid", "commit", "-qm", "direct binding")
            manifest = [{"port": str(port)}]

            receipt.write_bytes(raw_receipt + b" ")
            with self.assertRaisesRegex(ValueError, "raw bytes changed"):
                port_modules.render_locked_json_settings(manifest, revision, write=True)
            self.assertEqual(output.read_bytes(), old)
            self.assertEqual(lock.read_bytes(), locked)
            receipt.unlink()
            with self.assertRaisesRegex(ValueError, "policy set changed"):
                port_modules.render_locked_json_settings(manifest, revision, write=True)
            receipt.write_bytes(raw_receipt)

            preview = port_modules.render_locked_json_settings(manifest, revision)
            self.assertFalse(preview[0]["fresh_archive_verified"])
            self.assertEqual(preview[0]["retained_settings_provider_receipt_sha256"], provider_digest)
            self.assertEqual(preview[0]["changes"], [port_settings.OUTPUT, port_modules.LOCK])
            self.assertEqual(output.read_bytes(), old)
            self.assertEqual(lock.read_bytes(), locked)
            port_modules.render_locked_json_settings(manifest, revision, write=True)
            self.assertEqual(output.read_bytes(), expected)
            actual, previous = json.loads(lock.read_bytes()), json.loads(locked)
            self.assertEqual(actual["modules"]["settings"]["rules"][provider.RECEIPT], provider_digest)
            self.assertEqual(receipt.read_bytes(), raw_receipt)
            self.assertEqual(set(actual["modules"]["settings"]["rules"]), set(previous["modules"]["settings"]["rules"]))
            del actual["modules"]["settings"]
            del previous["modules"]["settings"]
            self.assertEqual(actual, previous)
            self.assertEqual(port_modules.render_locked_json_settings(manifest, revision)[0]["changes"], [])
            # The real original and provider class-proof path is still independently required.
            self.assertEqual(port_modules.refresh([entry])[0]["changes"], [])
            self.assertEqual(output.read_bytes(), expected)

    def test_self_closing_constructor_and_direct_factory(self):
        code = CLIENT.replace('4.0);', '4.0); b.pop();').replace(
            'Base value = new Base(b, label, path);', 'return new Base(b, label, path);'
        ).replace('        b.pop();\n        return value;', '')
        _, lib, rules, report = self.releases(code)
        del rules["provider"]["groups"]["demo/Multi"]
        proof = provider.capture(lib, report["owners"]["demo/Client"], rules["provider"])
        selected = port_settings.select(report, rules, proof=proof)
        self.assertEqual(selected["manual"]["defaults"], [1.5])
        self.assertNotIn("automatic", selected)

    def test_malformed_and_changed_receipts_are_rejected(self):
        _, lib, rules, report = self.releases()
        row = report["owners"]["demo/Client"]
        proof = provider.capture(lib, row, rules["provider"])
        with self.assertRaisesRegex(ValueError, "digest mismatch"):
            provider.capture(lib, row, rules["provider"] | {"sha256": "0" * 64})
        for key, value in ((1, "other"), (3, True), (3, float("nan")), (3, 4.5), (4, 0.5), (5, 8.0)):
            bad = deepcopy(proof)
            bad["groups"]["demo/Base"]["values"][0][key] = value
            with self.subTest(key=key, value=value), self.assertRaises(ValueError):
                port_settings.select(report, rules, proof=bad)
        for key, value in ((2, "factor"), (3, 10**500), (3, 6.0), (3, True)):
            bad = deepcopy(proof)
            bad["groups"]["demo/Multi"]["values"][1][key] = value
            with self.subTest(key=key, value=value), self.assertRaises(ValueError):
                port_settings.select(report, rules, proof=bad)
        for name, value in (("factory", None), ("descriptor", "()V"), ("values", [])):
            bad = deepcopy(proof)
            bad["groups"]["demo/Base"][name] = value
            with self.subTest(name=name), self.assertRaises(ValueError):
                port_settings.select(report, rules, proof=bad)

    def test_no_substitution_renaming_or_computation_in_provider_chain(self):
        for old, new in (("return value;", "return null;"), ("1.5,", "Math.random(),"),
                         ("super(b, label, path)", "super(b, path, label)"),
                         ("final IntValue cells", "IntValue cells"),
                         ('"Automatic", "automatic"', '"Automatic", "other"'),
                         ('"cells", 6, 1, 12', '"rate", 6, 1, 12'),
                         ('"cells", 6, 1, 12', '"cells", 13, 1, 12'),
                         ("b.pop();", "b.comment(label);"),
                         (".push(path)", ".push(label)")):
            _, lib, rules, report = self.releases(CLIENT.replace(old, new))
            with self.subTest(old=old), self.assertRaises(ValueError):
                provider.capture(lib, report["owners"]["demo/Client"], rules["provider"])
