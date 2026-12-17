"""Exercise class-file extraction, migration guards and live settings fixtures."""

import json
import zipfile

import port_modules
import port_settings
import port_settings_probe
from port_test_fixture import JavaFixture

SPEC = """
public class ModConfigSpec {
    public static class IntValue {}
    public static class DoubleValue {}
    public static class BooleanValue {}
    public static class Builder {
        public Builder comment(String s) { return this; }
        public Builder translation(String s) { return this; }
        public IntValue defineInRange(String key, int value, int min, int max) { throw new AssertionError(); }
        public DoubleValue defineInRange(String key, double value, double min, double max) { throw new AssertionError(); }
        public BooleanValue define(String key, boolean value) { throw new AssertionError(); }
    }
}"""
SERVER = """
import net.neoforged.neoforge.common.ModConfigSpec.*;
class Server {
    final IntValue radius;
    final BooleanValue enabled;
    final Box crate;
    Server(Builder b) {
        radius = b.comment("range: 1 to 10").defineInRange("radius", 3, 1, 10);
        enabled = b.define("enabled", true);
        crate = new Box(b, "Oak Crate", 12, 2);
    }
    static class Box {
        final IntValue size, upgrades;
        Box(Builder b, String name, int count, int extra) {
            size = b.defineInRange("size", count, 1, 64);
            upgrades = b.defineInRange("upgrades", extra, 0, 8);
        }
    }
}"""
BOX = "demo/Server$Box"
RULES = dict(owner="demo/Server", values={"radius": ["u8", 1, 10], "enabled": ["bool"]},
             groups={BOX: [["size", "usize", 1, 64], ["upgrades", "u8", 0, 8]]},
             blocks=dict(namespace="demo", tokens={}, groups={BOX: {"size": "slots:int", "upgrades": "max:byte"}}))


class SettingsTest(JavaFixture):
    def jar(self, name, source=SERVER):
        self.compile_fixture({port_settings.SPECS[0]: SPEC, "demo/Server": source})
        archive = self.root / (name + ".jar")
        with zipfile.ZipFile(archive, "w") as jar:
            jar.writestr("fabric.mod.json", '{"id":"demo"}')
            jar.writestr("assets/demo/blockstates/oak_crate.json", "{}")
            for path in (self.root / "demo").glob("*.class"):
                jar.write(path, path.relative_to(self.root))
        return str(archive)

    def test_literal_leaf_keys_and_double_ranges_are_review_only(self):
        scan = port_settings.scan(self.jar("aliases", """
import net.neoforged.neoforge.common.ModConfigSpec.*;
class Server {
    final BooleanValue enabled;
    final IntValue rows;
    final DoubleValue ratio, scale;
    Server(Builder b) {
        enabled = b.comment("Not the key").define("Enable harvesting", false);
        rows = b.translation("gui.rows").defineInRange("Row count", 7, 1, 16);
        ratio = b.comment("Not its name").defineInRange("Loss per step", 0.625, -0.5, 2.25);
        scale = b.defineInRange("scale", 1.0, 0.0, 2.0);
    }
}
class Other {
    final BooleanValue enabled;
    Other(Builder b) { enabled = b.define("Enable harvesting", true); }
}"""))
        owner = scan["owners"]["demo/Server"]
        builder = port_settings.SPECS[0] + "$Builder"
        self.assertEqual(owner["descriptor"], f"(L{builder};)V")
        self.assertFalse(owner["values"] or owner["initializers"])
        values = {field: row["literal"] for field, row in owner["review"].items()}
        self.assertEqual(values["ratio"], dict(
            key="Loss per step", operand=0.625, bounds=[-0.5, 2.25],
            factory=[builder, "defineInRange", f"(Ljava/lang/String;DDD)L{port_settings.SPECS[0]}$DoubleValue;"]))
        self.assertEqual(values["scale"]["key"], "scale")
        self.assertEqual(values["enabled"]["key"], "Enable harvesting")
        self.assertIs(values["enabled"]["operand"], False)
        self.assertIs(scan["owners"]["demo/Other"]["review"]["enabled"]["literal"]["operand"], True)
        self.assertEqual(values["rows"]["key"], "Row count")
        self.assertEqual(values["rows"]["bounds"], [1, 16])
        for name, rule in {"enabled": ["bool"], "rows": ["u8", 1, 16], "scale": ["u8", 0, 2]}.items():
            for source in ("values", "initializers"):
                with self.subTest(name=name, source=source), self.assertRaisesRegex(ValueError, "review literal"):
                    port_settings.select(scan, {"owner": "demo/Server", source: {name: rule}})

    def test_opaque_keys_computed_operands_and_duplicate_leaf_names_stay_unresolved(self):
        scan = port_settings.scan(self.jar("unsafe-keys", """
import net.neoforged.neoforge.common.ModConfigSpec.*;
class Server {
    final BooleanValue known, alias, dynamic, opaque, receiver, generated;
    final DoubleValue range, computed, limit, infinite;
    Server(Builder b) {
        known = b.define("known", true);
        alias = b.define("known", false);
        dynamic = b.define(key(), true);
        opaque = b.define("Key  with two spaces", false);
        receiver = other(b).define("Other builder", true);
        generated = b.comment(key()).define("Computed metadata", true);
        range = b.defineInRange("Not in range", 2.0, 0.25, 1.25);
        computed = b.defineInRange("Dynamic value", Math.random(), 0.0, 1.0);
        limit = b.defineInRange("Dynamic limit", 1.0, 0.0, Math.max(2.0, 4.0));
        infinite = b.defineInRange("No ceiling", 1.0, 0.0, Double.POSITIVE_INFINITY);
    }
    static String key() { return "Dynamic key"; }
    static Builder other(Builder b) { return b; }
}"""))
        row = scan["owners"]["demo/Server"]
        self.assertFalse(row["values"] or row["initializers"])
        self.assertEqual(len(row["review"]), 10)
        for entry in row["review"].values():
            self.assertNotIn("literal", entry)
        for name in ("known", "alias"):
            self.assertIn("ambiguous settings key", row["review"][name]["reason"])
        changed = SERVER.replace('defineInRange("size"', 'defineInRange("Box size"')
        with self.assertRaisesRegex(ValueError, "expected key"):
            port_settings.select(port_settings.scan(self.jar("group-key", changed)), RULES)

    def test_reviewed_constructor_arguments_and_transparent_factories(self):
        source = """
import net.neoforged.neoforge.common.ModConfigSpec.Builder;
class UpgradeSettings {
    final Layout basic, advanced, computed, renamed, indirect;
    final Width row;
    Layout mutable;
    UpgradeSettings(Builder b) {
        basic = new Layout(b, "Basic", "basic", 9, 3, 3);
        advanced = make(b, "Advanced", "advanced", 16, 4, 5);
        computed = new Layout(b, "Computed", "computed", Math.max(2, 3), 3, 3);
        renamed = new Layout(b, "Renamed", "other", 6, 4, 1);
        indirect = swap(b, "Indirect", "indirect", 3, 4, 5);
        mutable = new Layout(b, "Mutable", "mutable", 9, 3, 3);
        row = new Width(b, "Row", "row", 8);
    }
    static Layout make(Builder b, String label, String path, int n, int w, int r) {
        return new Layout(b, label, path, n, w, r);
    }
    static Layout swap(Builder b, String label, String path, int n, int w, int r) {
        return new Layout(b, label, path, w, n, r);
    }
}
class Layout { Layout(Builder b, String label, String key, int n, int w, int r) {} }
class Width { Width(Builder b, String label, String key, int n) {} }
"""
        self.compile_fixture({port_settings.SPECS[0]: SPEC, "demo/UpgradeSettings": source})
        jar = self.root / "forward.jar"
        with zipfile.ZipFile(jar, "w") as archive:
            # The two constructor implementations are supplied by another release.
            archive.write(self.root / "demo/UpgradeSettings.class", "demo/UpgradeSettings.class")
        scan = port_settings.scan(jar)
        layout = dict(fields=["basic", "advanced"],
                      parameters=[["slots", "usize", 1, 20], ["width", "usize", 1, 6], ["range", "u8", 1, 20]])
        width = dict(fields=["row"], parameters=[["slots", "usize", 1, 20]])
        rules = dict(owner="demo/UpgradeSettings", forwarded={"demo/Layout": layout, "demo/Width": width})
        selected = port_settings.select(scan, rules)
        self.assertEqual(selected["advanced"]["factory"][1], "make")
        self.assertEqual(selected["basic"]["defaults"], [9, 3, 3])
        native = port_settings.module(selected)
        self.assertIn(b"const ROW: usize = 8;", native)
        self.assertIn(b"const ADVANCED: (usize, usize, u8) = (16, 4, 5);", native)
        for bad in ("computed", "renamed", "indirect", "mutable", "missing", "row"):
            with self.subTest(bad=bad), self.assertRaises(ValueError):
                port_settings.select(scan, dict(rules, forwarded={"demo/Layout": dict(layout, fields=[bad])}))
        for bad in (dict(fields=["basic", "basic"]), dict(parameters=layout["parameters"][:2]),
                    dict(parameters=[["slots", "u8", 1, 10], *layout["parameters"][1:]])):
            with self.subTest(bad=bad), self.assertRaises(ValueError):
                port_settings.select(scan, dict(rules, forwarded={"demo/Layout": layout | bad}))
        for changed in (dict(factory=None), dict(defaults=[12, 4, 5])):
            with self.assertRaises(ValueError):
                port_settings.check_update(selected, dict(selected, advanced=selected["advanced"] | changed))

    def test_settings_from_other_builders_keep_owners_and_bounds_separate(self):
        other = """
class Extra {
    final BooleanValue active;
    final IntValue radius;
    Extra(Builder b) {
        active = b.define("active", false);
        radius = b.defineInRange("radius", 12, 1, 30);
    }
}"""
        report = port_settings.scan(self.jar("multi", SERVER + other))
        extra = {"demo/Extra": {"active": ["bool"]}}
        selected = port_settings.select(report, dict(RULES, additional_values=extra))
        self.assertIn(b"const ACTIVE: bool = false;", port_settings.module(selected))
        self.assertEqual(selected["crate"]["block"], "demo:oak_crate")
        for bad in ({"demo/Missing": extra["demo/Extra"]},
                    {"demo/Extra": {"radius": ["u8", 1, 30]}},
                    {"demo/Extra": {"enabled": ["bool"]}},
                    {"demo/Extra": {"active": ["u8"]}},
                    {"demo/Extra": []}):
            with self.subTest(bad=bad), self.assertRaises(ValueError):
                port_settings.select(report, dict(RULES, additional_values=bad))

    def test_release_update_replays_profiles_and_never_shrinks_a_saved_capacity(self):
        old = self.jar("old")
        fields = port_settings.select(port_settings.scan(old), RULES)
        scenario = port_settings_probe.scenario(fields, "demo").decode()
        self.assertIn("demo:oak_crate if data block 1024 150 1024 {slots:12,max:2b}", scenario)
        self.assertIn("settings-1-0", scenario)
        self.assertIn("{slots:13,max:3b}", scenario.split("stop\nstart")[1])
        port = self.root / "native"
        (port / "src").mkdir(parents=True)
        (port / "Cargo.toml").write_text('[package]\nname="demo"\n')
        (port / "settings-rules.json").write_text(json.dumps(RULES))
        output = port / port_settings.OUTPUT
        output.write_bytes(port_settings.module(fields))
        self.assertIn("const ENABLED: bool = true;", output.read_text())
        self.assertIn("const RADIUS: u8 = 3;", output.read_text())
        entry = dict(jar=old, port=str(port))
        port_modules.refresh([entry], ["settings"], write=True, explicit=True)
        newer = self.jar("more", SERVER.replace("12, 2", "24, 3"))
        port_modules.refresh([dict(entry, jar=newer, against=old)], write=True, explicit=True)
        self.assertIn("const CRATE: (usize, u8) = (24, 3);", output.read_text())
        locked = (port / port_modules.LOCK).read_bytes()
        with self.assertRaisesRegex(ValueError, "review saved data"):
            port_modules.refresh([dict(entry, against=newer)], write=True, explicit=True)
        self.assertEqual((port / port_modules.LOCK).read_bytes(), locked)
        self.assertIn("(24, 3)", output.read_text())

    def test_review_unsafe_sources_and_changed_bindings(self):
        variants = {
            "branch": SERVER.replace("12, 2", "b == null ? 3 : 12, 2"),
            "computed": SERVER.replace("12, 2", "Math.max(4, 12), 2"),
            "swapped": SERVER.replace("count, 1,", "extra, 1,").replace("extra, 0,", "count, 0,"),
            "mutable": SERVER.replace("final Box", "Box"),
            "changed": SERVER.replace("1, 64", "1, 128"),
            "unbound": SERVER.replace("Oak Crate", "Iron Crate"),
        }
        self.compile_fixture({port_settings.SPECS[0]: SPEC, **{
            "demo/" + name: source.replace("Server", name) for name, source in variants.items()}})
        jar = self.root / "unsafe.jar"
        with zipfile.ZipFile(jar, "w") as archive:
            for path in (self.root / "demo").glob("*.class"):
                archive.write(path, path.relative_to(self.root))
            archive.writestr("assets/demo/blockstates/oak_crate.json", "{}")
        scan = port_settings.scan(jar)
        for name in variants:
            with self.subTest(name=name):
                policy = json.loads(json.dumps(RULES).replace("Server", name))
                self.assertIn(policy["owner"], scan["owners"])
                with self.assertRaises(ValueError):
                    port_settings.select(scan, policy)

    def test_explicit_constructor_defaults_refuse_reassignment_outside_the_builder(self):
        self.compile_fixture({port_settings.SPECS[0]: SPEC, "demo/Menu": """
            import net.neoforged.neoforge.common.ModConfigSpec.*;
            class Menu {
                IntValue rows;
                Menu(Builder b) {
                    rows = b.comment("Visible rows").translation("gui.rows").defineInRange("rows", 5, 1, 8);
                }
            }
            class Later {
                void replace(Menu target, IntValue other) {
                    try { target.rows = other; } catch (RuntimeException e) {}
                }
            }"""})
        jar = self.root / "options.jar"
        with zipfile.ZipFile(jar, "w") as archive:
            archive.write(self.root / "demo/Menu.class", "demo/Menu.class")
        report = port_settings.scan(jar)
        policy = dict(owner="demo/Menu", initializers={"rows": ["usize", 1, 8]})
        with self.assertRaisesRegex(ValueError, "unsupported scalar"):
            port_settings.select(report, dict(owner="demo/Menu", values=policy["initializers"]))
        self.assertEqual(port_settings.select(report, policy)["rows"]["defaults"], [5])
        with zipfile.ZipFile(jar, "a") as archive:
            archive.write(self.root / "demo/Later.class", "demo/Later.class")
        with self.assertRaisesRegex(ValueError, "settings writer"):
            port_settings.select(port_settings.scan(jar), policy)

    def test_plain_forge_scalar(self):
        spec = port_settings.SPECS[1]
        self.compile_fixture({spec: SPEC.replace("ModConfigSpec", "ForgeConfigSpec"),
                              "demo/Options": """
            import net.minecraftforge.common.ForgeConfigSpec.*;
            class Options {
                final IntValue range;
                Options(Builder b) { range = b.defineInRange("range", 7, 1, 32); }
            }"""})
        jar = self.root / "forge.jar"
        with zipfile.ZipFile(jar, "w") as archive:
            archive.write(self.root / "demo/Options.class", "demo/Options.class")
        chosen = port_settings.select(port_settings.scan(jar),
                                      dict(owner="demo/Options", values={"range": ["u32", 1, 32]}))
        self.assertEqual(chosen["range"]["defaults"], [7])
