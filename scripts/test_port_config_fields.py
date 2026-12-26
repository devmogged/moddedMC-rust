"""Native defaults require direct, unambiguous, annotated Java fields."""

import zipfile

import port_config_fields
import port_settings
from port_jar import Release, reuse_release_metadata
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
    def test_cloth_autoconfig_requires_a_named_model_and_single_direct_primitive_writers(self):
        model = """
import me.shedaniel.autoconfig.annotation.Config;
import me.shedaniel.autoconfig.ConfigData;
@Config(name="demo/client")
public class Options implements ConfigData {
    public boolean visible = false;
    public int limit = -1;
    public float scale = 0.375f;
    public double speed = 1.25;
    public long ticks = 8000000000L;
    public boolean computed = Boolean.getBoolean("override");
    public int edited = 2;
    public float invalid = Float.NaN;
    public boolean unset;
    public static boolean global = true;
    public transient boolean cached = true;
    public final boolean fixed = true;
    private boolean internal = false;
    @Config(name="other")
    public static class Unrelated { public boolean enabled = true; }
    @other.Config
    public static class WrongAnnotation implements ConfigData { public boolean enabled = true; }
    public static class Unnamed implements ConfigData { public boolean enabled = true; }
    @Config(name="second")
    public static class Overloaded implements ConfigData {
        public boolean extra = true;
        public Overloaded() {}
        public Overloaded(int count) { this(); }
    }
}
class Writer { void write(Options options) { options.edited = 3; } }
"""
        self.compile_fixture({
            "me/shedaniel/autoconfig/annotation/Config": ANNOTATION.replace("{}", "{ String name(); }"),
            "me/shedaniel/autoconfig/ConfigData": "public interface ConfigData {}",
            "other/Config": ANNOTATION, "demo/Options": model,
        })
        path = self.root / "cloth.jar"
        with zipfile.ZipFile(path, "w") as jar:
            for file in (self.root / "demo").glob("*.class"):
                jar.write(file, file.relative_to(self.root))
        report = port_settings.scan(path)
        draft = port_settings.drafts(report)
        owner = "demo/Options"
        rules = dict(owner=owner, auto_config="demo/client", literals={
            "visible": ["bool"], "limit": ["i32"], "scale": ["f32"], "speed": ["f64"],
        })
        self.assertEqual(draft["suggestions"], {owner: rules})
        self.assertEqual(set(draft["review"][owner]), {"computed", "edited", "invalid", "unset", "ticks"})
        self.assertIn("unsupported", draft["review"][owner]["ticks"])
        self.assertIn("constructor", draft["review"][owner + "$Overloaded"]["extra"])
        chosen = port_settings.select(report, rules)
        rust = port_settings.module(chosen)
        for expected in (b"VISIBLE: bool = false;", b"LIMIT: i32 = -1;", b"SCALE: f32 = 0.375;",
                         b"SPEED: f64 = 1.25;"):
            self.assertIn(expected, rust)
        for change in ({"auto_config": "another"}, {"literals": {"scale": ["f64"]}},
                       {"literals": {"limit": ["u8", 0, 10]}}, {"literals": {"edited": ["i32"]}}):
            with self.subTest(change=change), self.assertRaises(ValueError):
                port_settings.select(report, rules | change)
        with self.assertRaises(ValueError):
            port_settings.select(report, dict(owner=owner, literals={"visible": ["bool"]}))
        with zipfile.ZipFile(path, "a") as jar:
            jar.write(self.root / "demo/Writer.class", "META-INF/versions/25/demo/Writer.class")
        with reuse_release_metadata():
            Release(path)
            with self.assertRaisesRegex(ValueError, "version-specific settings writer"):
                port_settings.scan(path)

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
