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
    public static class Builder {
        public Builder comment(String s) { return this; }
        public Builder push(String s) { return this; }
        public Builder pop() { return this; }
        public DoubleValue defineInRange(String key, double value, double min, double max) { throw new AssertionError(); }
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


class LibrarySettingsTest(JavaFixture):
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
