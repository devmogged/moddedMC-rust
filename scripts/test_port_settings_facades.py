"""Compile only synthetic Java sources; never execute the settings initializer."""

import hashlib
import shutil
import subprocess
import tempfile
import unittest
import zipfile
from pathlib import Path

import port_settings
from port_settings_facades import literals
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


if __name__ == "__main__":
    unittest.main()
