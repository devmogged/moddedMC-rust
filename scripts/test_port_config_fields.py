"""Native defaults require direct, unambiguous, annotated Java fields."""

import zipfile

import port_config_fields
import port_settings
from port_test_fixture import JavaFixture


ANNOTATION = """
@java.lang.annotation.Retention(java.lang.annotation.RetentionPolicy.RUNTIME)
public @interface Config {}
"""
OPTIONS = """
import org.violetmoon.zeta.config.Config;
class Options {
    @Config static int distance = 11;
    @Config static boolean active = false;
    @Config boolean manual = true;
    @Config static int second = 10;
    @Config static int computed = identity(2);
    @Config static int unset;
    @Config static final int immutable = 40;
    @other.Config static int unrelated = 40;
    static int identity(int n) { return n; }
    static int unmarked = 10;
}
class Conditional {
    @Config static int reach = Math.random() < .3 ? 2 : 3;
}
class Overloaded {
    @Config boolean always = true;
    Overloaded() {}
    Overloaded(boolean flag) { this(); }
}
class Constructor {
    @Config int retries;
    Constructor() { retries = 12; }
}
class OtherWriter {
    static void change() { Options.second = 1; }
    void adjust(Constructor config) { config.retries = 1; }
}
"""


class AnnotatedSettingsTest(JavaFixture):
    def test_static_and_instance_fields_bind_only_at_their_initializer(self):
        self.compile_fixture({"org/violetmoon/zeta/config/Config": ANNOTATION, "other/Config": ANNOTATION,
                              "demo/Options": OPTIONS})
        path = self.root / "options.jar"
        with zipfile.ZipFile(path, "w") as jar:
            jar.writestr("fabric.mod.json", '{"id":"demo"}')
            for file in (self.root / "demo").glob("*.class"):
                jar.write(file, file.relative_to(self.root))
        report = port_settings.scan(path)
        drafts = port_settings.drafts(report)
        self.assertEqual(drafts["suggestions"]["demo/Options"]["literals"],
                         {"active": ["bool"], "manual": ["bool"]})
        self.assertIn("distance", drafts["review"]["demo/Options"])
        self.assertIn("second", drafts["review"]["demo/Options"])
        policy = dict(owner="demo/Options", literals=dict(distance=["u8", 6, 255], active=["bool"],
                                                          manual=["bool"]))
        selection = port_settings.select(report, policy)
        self.assertEqual(selection["active"]["defaults"], [False])
        self.assertEqual(selection["manual"]["descriptor"], "INSTANCE:Z")
        self.assertIn(b"const DISTANCE: u8 = 11;", port_settings.module(selection))
        self.assertIn(b"const MANUAL: bool = true;", port_settings.module(selection))
        for name, reason in (("second", "ambiguous"), ("computed", "expected literal"),
                             ("unset", "missing"), ("unrelated", "missing"), ("unmarked", "missing"),
                             ("immutable", "missing")):
            with self.subTest(field=name), self.assertRaisesRegex(ValueError, reason):
                port_settings.select(report, dict(owner="demo/Options", literals={name: ["u8", 1, 20]}))
        for owner, name, reason in (("Conditional", "reach", "conditional"), ("Overloaded", "always", "constructor"),
                                    ("Constructor", "retries", "ambiguous")):
            with self.subTest(owner=owner), self.assertRaisesRegex(ValueError, reason):
                port_settings.select(report, dict(owner=f"demo/{owner}", literals={name: ["bool"]}))
        with self.assertRaisesRegex(ValueError, "release changed"):
            port_config_fields.references(path, "0" * 64, {"distance"})

    def test_only_reviewed_types_ranges_and_storage_are_admitted(self):
        fields = dict(count=dict(storage="STATIC", descriptor="I", operand=256),
                      flag=dict(storage="STATIC", descriptor="Z", operand=False))
        row = dict(literals=fields)
        for name, rule in (("count", ["u8", 0, 256]), ("count", ["u16", 0, 255]), ("count", ["usize", False, 300]),
                           ("count", ["bad", 0, 256]), ("count", ["bool"]), ("flag", ["u8", 0, 10])):
            with self.subTest(field=name, rule=rule), self.assertRaises(ValueError):
                list(port_config_fields.select(row, {name: rule}, port_settings.LIMITS))
        rules = dict(count=["u16", 64, 65535])
        before = dict(port_config_fields.select(row, rules, port_settings.LIMITS))
        fields["count"]["storage"] = "INSTANCE"
        after = dict(port_config_fields.select(row, rules, port_settings.LIMITS))
        with self.assertRaisesRegex(ValueError, "reclassified"):
            port_settings.check_update(before, after)
