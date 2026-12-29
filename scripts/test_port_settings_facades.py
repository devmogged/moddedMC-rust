"""Compile only synthetic Java sources; never execute the settings initializer."""

import hashlib
import shutil
import subprocess
import tempfile
import unittest
import zipfile
from pathlib import Path

import port_settings
from port_settings_facades import literals, multiple_literals
from port_factory_receivers import ClassIndex
from port_jar import Release

INIT = ("sample/Settings", "load", "()V")
WRAPPER = ("sample/Settings", "wrapped", "(Lsample/Bridge$ConfigBuilder;Ljava/lang/String;DDD)Lsample/Bridge$DoubleValue;")
SOURCE = """
package sample;
interface Platform { Bridge getConfigHelper(); }
interface Bridge {
  interface DoubleValue {}
  interface IntValue {}
  interface BooleanValue {}
  interface ConfigBuilder {
    void push(String name);
    void pop();
    void build();
    DoubleValue defineDouble(String name, double first, double low, double high);
    IntValue defineInt(String name, int first, int low, int high);
    BooleanValue defineBoolean(String name, boolean value);
  }
  ConfigBuilder commonBuilder(String config);
}
final class Services { static final Platform PLATFORM = null; }
class Settings {
  static Bridge.DoubleValue RATE;
  static Bridge.IntValue LIMIT;
  static Bridge.BooleanValue ENABLE;
  static void load() {
    var b = Services.PLATFORM.getConfigHelper().commonBuilder("demo/server.toml");
    b.push("tools");
    RATE = wrapped(b, "rate", 0.25, 0.0, 1.0);
    LIMIT = b.defineInt("limit", 7, 1, 10);
    ENABLE = b.defineBoolean("enabled", true);
    b.pop();
    b.build();
  }
  static Bridge.DoubleValue wrapped(Bridge.ConfigBuilder b, String key, double d, double lo, double hi) {
    return b.defineDouble(key, d, lo, hi);
  }
}
"""


class SettingsFacadeTests(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        javac = shutil.which("javac")
        if not javac:
            raise unittest.SkipTest("javac is required")
        cls.workspace = tempfile.TemporaryDirectory()
        cls.addClassCleanup(cls.workspace.cleanup)
        cls.root = Path(cls.workspace.name)
        src = cls.root / "Settings.java"
        src.write_text(SOURCE)
        compiled = cls.root / "classes"
        subprocess.run([javac, "-d", str(compiled), str(src)], check=True, capture_output=True)
        cls.classes = {p.relative_to(compiled).as_posix(): p.read_bytes() for p in compiled.rglob("*.class")}
        cls.platform_variants = {}
        for key, definition in (
            ("noninterface", "abstract class Platform { public abstract Bridge getConfigHelper(); }"),
            ("static", "interface Platform { static Bridge getConfigHelper() { return null; } }"),
        ):
            source = cls.root / "Platform.java"
            source.write_text("package sample; " + definition)
            fixture = cls.root / key
            subprocess.run([javac, "-cp", str(compiled), "-d", str(fixture), str(source)],
                           check=True, capture_output=True)
            cls.platform_variants[key] = (fixture / "sample/Platform.class").read_bytes()
        jar = cls.jar("table")
        with zipfile.ZipFile(jar) as z:
            frames = ClassIndex(z, Release(jar, normalize=False).hashes, {"--tables": "<type>"})
            frames.add([p[:-6] for p in cls.classes])
        cls.tables = frames.tables["--tables"]

    @classmethod
    def jar(cls, name, *, remove=None, extra=None):
        path = cls.root / f"{name}.jar"
        with zipfile.ZipFile(path, "w") as z:
            for member, raw in cls.classes.items():
                if member != remove:
                    z.writestr(member, raw)
            for member, raw in (extra or {}).items():
                z.writestr(member, raw)
        return path

    def test_opt_in_records_exact_arguments_without_promotion(self):
        jar = self.jar("plain")
        old = port_settings.scan(jar)
        report = port_settings.scan(jar, source_facades=True)
        row, = report.pop("source_facade_operands")
        self.assertEqual(report, old)
        self.assertEqual(row["status"], "source_only")
        self.assertEqual(row["runtime_provider"], "not_resolved")
        self.assertEqual(row["live_defaults"], "not_evaluated")
        self.assertEqual(row["config_path"], "demo/server.toml")
        self.assertEqual(row["entry"], INIT)
        self.assertEqual([(r["field"], r["path"], r["operand"], r["bounds"]) for r in row["rows"]], [
            ("RATE", ("tools", "rate"), 0.25, [0.0, 1.0]), ("LIMIT", ("tools", "limit"), 7, [1, 10]),
            ("ENABLE", ("tools", "enabled"), True, []),
        ])
        self.assertEqual(row["rows"][0]["wrapper"], WRAPPER)
        self.assertEqual(row["class_sources"], {f"sample/{owner}.class":
                         hashlib.sha256(self.classes[f"sample/{owner}.class"]).hexdigest()
                         for owner in ("Settings", "Bridge", "Bridge$ConfigBuilder", "Services", "Platform")})
        with self.assertRaisesRegex(ValueError, "missing or unsupported settings constructor"):
            port_settings.select(report, {"owner": "sample/Settings"})

    def test_rejects_swapped_category_two_arguments_and_computed_sites(self):
        body = self.tables[INIT]
        helper = self.tables[WRAPPER]
        changed = list(helper)
        changed[4], changed[5] = changed[5], changed[4]
        self.assertIsNone(literals(INIT[0], body, {**self.tables, WRAPPER: changed}))
        for before, after in (
            (("STORE", "0"), ("STORE", "1")),
            (("STRING", "rate"), ("STRING", "limit")),
            (("STRING", "demo/server.toml"), ("STRING", "../server.toml")),
            (("DOUBLE", "0.25"), ("DOUBLE", "2.0")),
            (("DOUBLE", "0.25"), ("GETSTATIC", "sample/Settings", "COMPUTED", "D")),
        ):
            with self.subTest(before=before, after=after):
                changed = list(body)
                changed[changed.index(before)] = after
                self.assertIsNone(literals(INIT[0], changed, self.tables))
        self.assertIsNone(literals(INIT[0], [*body[:6], ("IFEQ", "16"), *body[6:]], self.tables))
        foreign = ("other/Settings", *WRAPPER[1:])
        changed = list(body)
        changed[changed.index(("INVOKESTATIC", *WRAPPER))] = ("INVOKESTATIC", *foreign)
        self.assertIsNone(literals(INIT[0], changed, {**self.tables, foreign: helper}))

    def test_rejects_noninterface_and_static_public_declarations(self):
        for key, raw in self.platform_variants.items():
            with self.subTest(key=key):
                jar = self.jar(key, remove="sample/Platform.class", extra={"sample/Platform.class": raw})
                self.assertEqual(port_settings.scan(jar, source_facades=True)["source_facade_operands"], [])

    def test_requires_local_canonical_frames_and_refuses_version_shadows(self):
        for i, member in enumerate(("sample/Services.class", "sample/Platform.class", "sample/Bridge.class",
                                    "sample/Bridge$ConfigBuilder.class", "sample/Settings.class")):
            with self.subTest(member=member):
                missing = self.jar(f"missing{i}", remove=member)
                self.assertEqual(port_settings.scan(missing, source_facades=True)["source_facade_operands"], [])
                shadow = self.jar(f"shadow{i}", extra={"META-INF/versions/25/" + member: self.classes[member]})
                self.assertEqual(port_settings.scan(shadow, source_facades=True)["source_facade_operands"], [])


DIRECT_INIT = ("direct/Settings", "load", "()V")
DIRECT_SOURCE = """
package direct;
interface Platform { Bridge getConfigHelper(); }
interface Bridge {
  interface IntValue {}
  interface BooleanValue {}
  interface ConfigBuilder {
    void push(String name);
    void pop();
    void comment(String text);
    void build();
    IntValue defineInt(String name, int first, int low, int high);
    BooleanValue defineBoolean(String name, boolean value);
  }
  ConfigBuilder commonBuilder(String config);
}
final class Services { static final Platform PLATFORM = null; }
class Settings {
  static final String ROOT = "demo/";
  static final int AMOUNT = 7;
  static Bridge.IntValue FIRST_LIMIT, SECOND_LIMIT;
  static Bridge.BooleanValue FIRST_ENABLED, SECOND_ENABLED;
  private static void load() {
    var first = Services.PLATFORM.getConfigHelper().commonBuilder(ROOT + "one.toml");
    first.push("shared");
    first.comment("a literal descriptive note");
    FIRST_LIMIT = first.defineInt("limit", AMOUNT, 1, 10);
    FIRST_ENABLED = first.defineBoolean("enabled", true);
    first.pop();
    first.build();
    var second = Services.PLATFORM.getConfigHelper().commonBuilder(ROOT + "two.toml");
    second.push("shared");
    second.comment("another literal note");
    SECOND_LIMIT = second.defineInt("limit", -2, -5, 5);
    SECOND_ENABLED = second.defineBoolean("enabled", false);
    second.pop();
    second.build();
  }
}
"""


class MultiRootSettingsFacadeTests(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        javac = shutil.which("javac")
        if not javac:
            raise unittest.SkipTest("javac is required")
        cls.workspace = tempfile.TemporaryDirectory()
        cls.addClassCleanup(cls.workspace.cleanup)
        cls.root = Path(cls.workspace.name)
        src = cls.root / "DirectSettings.java"
        extras = "".join(
            f"""
class Extra{i} {{
  static void read() {{
    var b = Services.PLATFORM.getConfigHelper().commonBuilder("extra/{i}.toml");
    b.defineBoolean("enabled", true);
    b.build();
  }}
}}
""" for i in range(16))
        src.write_text(DIRECT_SOURCE + extras, encoding="utf-8")
        legacy = cls.root / "Settings.java"
        legacy.write_text(SOURCE, encoding="utf-8")
        compiled = cls.root / "classes"
        subprocess.run([javac, "-d", str(compiled), str(src), str(legacy)], check=True, capture_output=True)
        classes = {p.relative_to(compiled).as_posix(): p.read_bytes() for p in compiled.rglob("*.class")}
        cls.direct = {p: raw for p, raw in classes.items() if p.startswith("direct/") and not p.startswith("direct/Extra")}
        cls.extra = {p: raw for p, raw in classes.items() if p.startswith("direct/Extra")}
        cls.legacy = {p: raw for p, raw in classes.items() if p.startswith("sample/")}
        variant = cls.root / "Bridge.java"
        variant.write_text(DIRECT_SOURCE.split("final class Services", 1)[0].replace(
            "    void comment(String text);\n", ""), encoding="utf-8")
        alternate = cls.root / "no-comment"
        subprocess.run([javac, "-d", str(alternate), str(variant)], check=True, capture_output=True)
        cls.no_comment = (alternate / "direct/Bridge$ConfigBuilder.class").read_bytes()
        jar = cls.jar("direct-table", cls.direct)
        with zipfile.ZipFile(jar) as z:
            frames = ClassIndex(z, Release(jar, normalize=False).hashes, {"--tables": "<type>"})
            frames.add([p[:-6] for p in cls.direct])
        cls.tables = frames.tables["--tables"]

    @classmethod
    def jar(cls, name, classes):
        path = cls.root / f"{name}.jar"
        with zipfile.ZipFile(path, "w") as z:
            for member, raw in classes.items():
                z.writestr(member, raw)
        return path

    def test_opt_in_records_both_closed_direct_roots_with_independent_paths(self):
        jar = self.jar("two-roots", self.direct)
        old = port_settings.scan(jar)
        report = port_settings.scan(jar, source_facades=True)
        first, second = report.pop("source_facade_operands")
        self.assertEqual(report, old)
        for profile, path, prefix, default, bounds, enabled in (
            (first, "demo/one.toml", "FIRST", 7, [1, 10], True),
            (second, "demo/two.toml", "SECOND", -2, [-5, 5], False),
        ):
            self.assertEqual(profile["entry"], DIRECT_INIT)
            self.assertEqual(profile["config_path"], path)
            self.assertEqual(profile["status"], "source_only")
            self.assertEqual(profile["runtime_provider"], "not_resolved")
            self.assertEqual(profile["live_defaults"], "not_evaluated")
            self.assertEqual([(r["field"], r["path"], r["operand"], r["bounds"], r["wrapper"]) for r in profile["rows"]], [
                (prefix + "_LIMIT", ("shared", "limit"), default, bounds, None),
                (prefix + "_ENABLED", ("shared", "enabled"), enabled, [], None),
            ])
            self.assertIn(("direct/Bridge$ConfigBuilder", "comment", "(Ljava/lang/String;)V"), profile["declarations"])
            self.assertEqual(profile["class_sources"], {f"direct/{owner}.class":
                             hashlib.sha256(self.direct[f"direct/{owner}.class"]).hexdigest()
                             for owner in ("Settings", "Bridge", "Bridge$ConfigBuilder", "Services", "Platform")})
        with self.assertRaisesRegex(ValueError, "missing or unsupported settings constructor"):
            port_settings.select(report, {"owner": "direct/Settings"})

    def test_method_is_whole_and_each_root_has_exact_receiver_key_bounds_and_build(self):
        body = self.tables[DIRECT_INIT]
        self.assertIsNotNone(multiple_literals(DIRECT_INIT[0], body))
        builder = "direct/Bridge$ConfigBuilder"
        build = ("INVOKEINTERFACE", builder, "build", "()V")
        pop = ("INVOKEINTERFACE", builder, "pop", "()V")
        first_build = body.index(build)
        for changed in (
            body[:first_build-1] + body[first_build+1:],
            body[:-3] + body[-1:],
            body[:body.index(pop)-1] + body[body.index(pop)+1:],
            [*body[:6], ("IFEQ", "8"), *body[6:]],
            [*body[:-1], ("LOAD", "0"), build, body[-1]],
        ):
            self.assertIsNone(multiple_literals(DIRECT_INIT[0], changed))
        for before, after in (
            (("STORE", "1"), ("STORE", "0")),
            (("LOAD", "1"), ("LOAD", "0")),
            (("STRING", "demo/two.toml"), ("STRING", "demo/one.toml")),
            (("STRING", "demo/two.toml"), ("STRING", "../other.toml")),
            (("TEXT",), ("GETSTATIC", "direct/Settings", "NOTE", "Ljava/lang/String;")),
            (("STRING", "enabled"), ("STRING", "limit")),
            (("INT", "7"), ("GETSTATIC", "direct/Settings", "COMPUTED", "I")),
            (("INT", "7"), ("INT", "11")),
            (("PUTSTATIC", "direct/Settings", "SECOND_LIMIT", "Ldirect/Bridge$IntValue;"),
             ("PUTSTATIC", "direct/Settings", "FIRST_LIMIT", "Ldirect/Bridge$IntValue;")),
        ):
            with self.subTest(before=before, after=after):
                changed = list(body)
                changed[changed.index(before)] = after
                self.assertIsNone(multiple_literals(DIRECT_INIT[0], changed))

    def test_missing_or_shadowed_interface_rejects_the_whole_method(self):
        member = "direct/Bridge$ConfigBuilder.class"
        for name, classes in (
            ("missing", {p: raw for p, raw in self.direct.items() if p != member}),
            ("no-comment", {**self.direct, member: self.no_comment}),
            ("shadow", {**self.direct, "META-INF/versions/25/" + member: self.direct[member]}),
        ):
            with self.subTest(name=name):
                report = port_settings.scan(self.jar(name, classes), source_facades=True)
                self.assertEqual(report["source_facade_operands"], [])

    def test_original_single_root_result_and_cap_remain_independent(self):
        old, = port_settings.scan(self.jar("legacy-only", self.legacy), source_facades=True)["source_facade_operands"]
        combined = port_settings.scan(self.jar("combined", {**self.legacy, **self.direct}),
                                      source_facades=True)["source_facade_operands"]
        self.assertEqual(combined[0], old)
        self.assertEqual([p["config_path"] for p in combined[1:]], ["demo/one.toml", "demo/two.toml"])
        crowded = port_settings.scan(self.jar("crowded", {**self.legacy, **self.direct, **self.extra}),
                                     source_facades=True)["source_facade_operands"]
        self.assertEqual(crowded, [old])


if __name__ == "__main__":
    unittest.main()
