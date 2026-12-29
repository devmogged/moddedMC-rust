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
AUTO_CONFIG_ENTRY = """
public final class ConfigEntry {
    @java.lang.annotation.Retention(java.lang.annotation.RetentionPolicy.RUNTIME)
    @java.lang.annotation.Target(java.lang.annotation.ElementType.FIELD)
    public @interface BoundedDiscrete {
        long min() default 0;
        long max();
    }
    @java.lang.annotation.Retention(java.lang.annotation.RetentionPolicy.RUNTIME)
    @java.lang.annotation.Target(java.lang.annotation.ElementType.FIELD)
    public @interface Category { String value(); }
}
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


    def test_autoconfig_explicit_ui_bounds_are_metadata_not_native_limits(self):
        model = """
import me.shedaniel.autoconfig.annotation.Config;
import me.shedaniel.autoconfig.annotation.ConfigEntry;
import me.shedaniel.autoconfig.ConfigData;
@Config(name="demo/server")
public class Ui implements ConfigData {
    @ConfigEntry.Category("general")
    @ConfigEntry.BoundedDiscrete(min=-2147483648L, max=2147483647L)
    public int bounded = 7;

    @ConfigEntry.BoundedDiscrete(min=0, max=0)
    public int withoutCategory = 0;

    @ConfigEntry.Category("editor")
    @ConfigEntry.BoundedDiscrete(min=1, max=2)
    public int outside = 7;

    @ConfigEntry.BoundedDiscrete(max=20)
    public int implicitMin = 1;

    @ConfigEntry.BoundedDiscrete(min=9, max=1)
    public int reversed = 3;

    @ConfigEntry.BoundedDiscrete(min=0, max=2147483648L)
    public int tooWide = 1;

    @ConfigEntry.BoundedDiscrete(min=-2147483649L, max=0)
    public int tooLow = 0;

    @ConfigEntry.BoundedDiscrete(min=0, max=1)
    public boolean flag = true;

    @ConfigEntry.BoundedDiscrete(min=0, max=1)
    public double scale = 0.25;

    @wrong.ConfigEntry.BoundedDiscrete(min=1, max=9)
    public int sameName = 2;

    @ConfigEntry.Category("display label")
    @ConfigEntry.BoundedDiscrete(min=0, max=5)
    public int opaqueCategory = 1;

    @ConfigEntry.Category("general")
    public int categoryOnly = 1;

    @ConfigEntry.BoundedDiscrete(min=0, max=5)
    public int edited = 1;

    @ConfigEntry.BoundedDiscrete(min=0, max=5)
    public int computed = identity(1);

    @ConfigEntry.BoundedDiscrete(min=0, max=5)
    public transient int cached = 1;

    @ConfigEntry.BoundedDiscrete(min=0, max=5)
    private int hidden = 1;

    static int identity(int n) { return n; }
}
class Writer { void edit(Ui ui) { ui.edited = 2; } }
"""
        sources = {
            "me/shedaniel/autoconfig/annotation/Config": ANNOTATION.replace("{}", "{ String name(); }"),
            "me/shedaniel/autoconfig/annotation/ConfigEntry": AUTO_CONFIG_ENTRY,
            "me/shedaniel/autoconfig/ConfigData": "public interface ConfigData {}",
            "wrong/ConfigEntry": AUTO_CONFIG_ENTRY,
            "demo/Ui": model,
        }
        self.compile_fixture(sources)

        def capture(name):
            path = self.root / f"{name}.jar"
            with zipfile.ZipFile(path, "w") as jar:
                for member in ("demo/Ui.class", "demo/Writer.class"):
                    jar.write(self.root / member, member)
            return path

        annotated = capture("annotated-ui")
        report = port_settings.scan(annotated)
        owner = "demo/Ui"
        row = report["owners"][owner]
        metadata = row["declared_autoconfig_ui"]
        bounded = "Lme/shedaniel/autoconfig/annotation/ConfigEntry$BoundedDiscrete;"
        category = "Lme/shedaniel/autoconfig/annotation/ConfigEntry$Category;"
        self.assertEqual(metadata, {
            "bounded": dict(annotation=bounded, bounds=[-(2**31), 2**31-1],
                            category="general", category_annotation=category),
            "withoutCategory": dict(annotation=bounded, bounds=[0, 0]),
            "outside": dict(annotation=bounded, bounds=[1, 2],
                            category="editor", category_annotation=category),
        })
        self.assertEqual(row["literals"]["outside"]["operand"], 7)
        self.assertIn("edited", row["review"])
        self.assertIn("computed", row["review"])

        # Only metadata differs; the annotation limits and category never constrain selection.
        plain = "\n".join(line for line in model.splitlines()
                          if not line.strip().startswith(("@ConfigEntry.", "@wrong.ConfigEntry.")))
        self.compile_fixture(sources | {"demo/Ui": plain})
        old = port_settings.scan(capture("plain-ui"))
        self.assertEqual({k: v for k, v in row.items() if k != "declared_autoconfig_ui"}, old["owners"][owner])
        self.assertEqual(port_settings.drafts(report), port_settings.drafts(old))
        policy = dict(owner=owner, auto_config="demo/server", literals={"outside": ["i32"], "bounded": ["i32"]})
        chosen = port_settings.select(report, policy)
        self.assertEqual(chosen, port_settings.select(old, policy))
        self.assertIn(b"OUTSIDE: i32 = 7;", port_settings.module(chosen))
        self.assertEqual(port_settings.module(chosen), port_settings.module(port_settings.select(old, policy)))

        # A marker-free versioned owner retains only base evidence, never selection.
        self.compile_fixture({"demo/Ui": "public class Ui {}"})
        with zipfile.ZipFile(annotated, "a") as jar:
            jar.write(self.root / "demo/Ui.class", "META-INF/versions/25/demo/Ui.class")
        shadowed = port_settings.scan(annotated)
        self.assertTrue(shadowed["owners"][owner]["versioned_owner"])
        self.assertEqual(shadowed["owners"][owner]["declared_autoconfig_ui"], metadata)
        with self.assertRaisesRegex(ValueError, "versioned settings owner"):
            port_settings.select(shadowed, policy)

    def test_same_annotation_name_with_wrong_element_type_is_not_a_range(self):
        self.compile_fixture({
            "me/shedaniel/autoconfig/annotation/Config": ANNOTATION.replace("{}", "{ String name(); }"),
            "me/shedaniel/autoconfig/annotation/ConfigEntry": AUTO_CONFIG_ENTRY.replace("long", "int"),
            "me/shedaniel/autoconfig/ConfigData": "public interface ConfigData {}",
            "demo/WrongWidth": """
import me.shedaniel.autoconfig.annotation.Config;
import me.shedaniel.autoconfig.annotation.ConfigEntry;
import me.shedaniel.autoconfig.ConfigData;
@Config(name="demo/width")
public class WrongWidth implements ConfigData {
    @ConfigEntry.BoundedDiscrete(min=1, max=5)
    public int amount = 3;
}
""",
        })
        path = self.root / "wrong-width.jar"
        with zipfile.ZipFile(path, "w") as jar:
            jar.write(self.root / "demo/WrongWidth.class", "demo/WrongWidth.class")
        row = port_settings.scan(path)["owners"]["demo/WrongWidth"]
        self.assertEqual(row["literals"]["amount"]["operand"], 3)
        self.assertNotIn("declared_autoconfig_ui", row)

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
