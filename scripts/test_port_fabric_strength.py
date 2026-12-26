"""Exercise Fabric material evidence without any game dependency or mod execution."""

import copy
import json
import unittest
import zipfile
from types import SimpleNamespace
from unittest.mock import patch

import port_fabric_strength as fabric
import port_materials
import port_native
from port_items import Registrations, method_groups
from port_jar import Release
from port_test_fixture import JavaFixture


class FabricStrength(JavaFixture):
    def test_static_service_and_immediate_registration(self):
        self.compile_fixture({
            "net/minecraft/class_2248": """
                public class class_2248 extends class_4970 {
                    public class_2248(class_2251 p) { throw new AssertionError(); }
                }
            """,
            "net/minecraft/class_2246": "public class class_2246 { public static class_2248 field_22108; }",
            "net/minecraft/class_3620": "public class class_3620 { public static class_3620 field_16020; }",
            "net/minecraft/class_4970": """
                public class class_4970 {
                    public static class class_2251 {
                        public static class_2251 method_9630(class_4970 b) { return null; }
                        public static class_2251 method_9637() { return null; }
                        public class_2251 method_31710(class_3620 c) { return this; }
                        public class_2251 method_29292() { return this; }
                        public class_2251 method_9629(float a, float b) { return this; }
                        public class_2251 method_9632(float a) { return this; }
                    }
                }
            """,
            "net/minecraft/class_5321": "public class class_5321 {}",
            "net/minecraft/class_7924": "public class class_7924 { public static class_5321 field_41254; }",
            "net/minecraft/class_7923": "public class class_7923 { public static class_7922 field_41175; }",
            "net/minecraft/class_7922": "public class class_7922 extends class_2378 {}",
            "net/minecraft/class_2960": "public class class_2960 { public class_2960(String n, String p) {} }",
            "net/minecraft/class_2378": """
                public class class_2378 {
                    public static Object method_10230(class_2378 r, class_2960 id, Object o) { return o; }
                }
            """,
            "demo/Platform": "public interface Platform { Helper getRegistryHelper(); }",
            "demo/PlatformImpl": """
                public class PlatformImpl implements Platform {
                    HelperImpl helper;
                    public Helper getRegistryHelper() {
                        if (helper == null) helper = new HelperImpl();
                        return helper;
                    }
                }
            """,
            "demo/HiddenWrite": """
                class HiddenWrite {
                    static void replace(PlatformImpl holder, HelperImpl value) {
                        try { holder.helper = value; }
                        catch (RuntimeException ignored) {}
                    }
                }
            """,
            "demo/Helper": """
                import java.util.function.Supplier;
                import net.minecraft.*;
                public interface Helper {
                    Wrapper<class_2248> create(class_5321 key, Supplier<class_2378> reg, String ns);
                    interface Wrapper<T> {
                        Supplier<T> register(String name, Supplier<T> factory);
                        void register();
                    }
                }
            """,
            "demo/HelperImpl": """
                import java.util.function.Supplier;
                import net.minecraft.*;
                public class HelperImpl implements Helper {
                    public Wrapper<class_2248> create(class_5321 key, Supplier<class_2378> reg, String ns) {
                        class_2378 registry = reg.get();
                        return new Immediate<>(registry, ns);
                    }
                    private static class Immediate<T> implements Wrapper<T> {
                        final class_2378 registry;
                        final String namespace;
                        Immediate(class_2378 r, String ns) { registry = r; namespace = ns; }
                        public void register() {}
                        public Supplier<T> register(String n, Supplier<T> supplier) {
                            class_2960 id = new class_2960(namespace, n);
                            T value = supplier.get();
                            class_2378.method_10230(registry, id, value);
                            return () -> value;
                        }
                    }
                }
            """,
            "demo/Services": """
                import java.util.ServiceLoader;
                class Services {
                    static final Platform P = load(Platform.class);
                    static <T> T load(Class<T> type) {
                        return ServiceLoader.load(type).findFirst()
                            .orElseThrow(() -> new IllegalStateException(type.getName()));
                    }
                }
            """,
            "demo/Blocks": """
                import java.util.function.Supplier;
                import net.minecraft.*;
                import net.minecraft.class_4970.class_2251;
                class Blocks {
                    static final Helper.Wrapper<class_2248> R = Services.P.getRegistryHelper()
                        .create(class_7924.field_41254, () -> class_7923.field_41175, "demo");
                    static void flush() { R.register(); }
                    static final Supplier<class_2248> A = R.register("pair", () -> new class_2248(
                        class_2251.method_9630(class_2246.field_22108).method_31710(class_3620.field_16020)
                        .method_9629(3f,8f).method_29292()));
                    static final Supplier<class_2248> B = R.register("single", () -> new class_2248(
                        class_2251.method_9637().method_9632(.2f)));
                    static final Supplier<class_2248> C = R.register("inherit", () -> new class_2248(
                        class_2251.method_9630(class_2246.field_22108)));
                }
            """,
        })
        path = self.root / "review.jar"
        with zipfile.ZipFile(path, "w") as jar:
            jar.writestr(fabric.FABRIC, json.dumps({"id": "demo", "depends": {"minecraft": "1.20.1"}}))
            for name in ("Platform", "Helper"):
                jar.writestr("META-INF/services/demo." + name, "demo." + name + "Impl\r\n")
            for file in (self.root / "demo").glob("*.class"):
                if file.name != "HiddenWrite.class":
                    jar.write(file, file.relative_to(self.root))
        _, plain = next(port_native.analyze_many([path], ("blocks",)))
        self.assertEqual(plain, {"blocks": ({}, {})})
        _, result = next(port_native.analyze_many([path], ("blocks", "factory_strength")))
        self.assertEqual(result["blocks"], plain["blocks"])
        checks, review = result["factory_strength"]
        self.assertEqual(set(checks), {"demo:pair", "demo:single"}, review)
        self.assertEqual(checks["demo:pair"]["expected"], dict(hardness=3., resistance=8.))
        self.assertEqual(checks["demo:single"]["expected"], dict(hardness=.2, resistance=.2))
        self.assertEqual(checks["demo:pair"]["factory_strength"]["mapping_reference"], fabric.MAPPING_REFERENCE)
        self.assertEqual(checks["demo:pair"]["factory_strength"]["mapping_reference_sha256"],
                         fabric.MAPPING_REFERENCE_SHA256)
        self.assertEqual(review, {"demo:inherit": "no literal strength override"})

        # No ordinary registry marker in this method, and a try/catch makes
        # --tables opaque. The independent direct-write scan must still find it.
        hidden = self.root / "hidden-writer.jar"
        with zipfile.ZipFile(path) as source, zipfile.ZipFile(hidden, "w") as target:
            for name in source.namelist():
                target.writestr(name, source.read(name))
            target.write(self.root / "demo/HiddenWrite.class", "demo/HiddenWrite.class")
        checks_hidden, review_hidden = fabric.analyze(Release(hidden))
        self.assertEqual(checks_hidden, {})
        self.assertEqual(review_hidden, {"demo:*": "ambiguous helper dispatch across top-level field writes"})

        reg = Registrations()
        reg.markers = (b"demo/",)
        Release(path, reg)
        methods = next(method_groups([reg], "--tables"))
        classes = next(method_groups([reg], "--goals"))
        with zipfile.ZipFile(path) as jar:
            wrapper, rows, field = fabric.declarations(methods, classes, jar.read, "demo")
            self.assertEqual(field, ("GETFIELD", "demo/PlatformImpl", "helper", "Ldemo/HelperImpl;"))
            self.assertEqual(wrapper, "demo/HelperImpl$Immediate")
            self.assertEqual(set(rows), set(checks) | set(review))
            tests = [
                ("demo/Blocks", "<clinit>", 3, ("GETSTATIC", "dynamic", "other", fabric.KEY)),
                ("demo/Blocks", "<clinit>", 14, ("STRING", "pair")),
                ("demo/Blocks", "<clinit>", 10, ("?",)),
                ("demo/PlatformImpl", "getRegistryHelper", 3, ("IFNONNULL", "9")),
                ("demo/HelperImpl", "create", 1, fabric.L1),
                (wrapper, "<init>", 8, ("PUTFIELD", wrapper, "other", fabric.STR)),
                (wrapper, "register", 9, ("INVOKESTATIC", "other", "run", "()Ljava/lang/Object;")),
                (wrapper, "register", 15, (*fabric.CALL[:-1], "()V")),
                (wrapper, "register", 17, fabric.L1),
            ]
            for owner, name, index, change in tests:
                with self.subTest(name=name, index=index):
                    altered = copy.deepcopy(methods)
                    ops, = [ops for (c, n, _), ops in altered.items() if c == owner and n == name
                            and (name != "register" or len(ops) == 20)]
                    ops[index] = change
                    with self.assertRaises(ValueError):
                        fabric.declarations(altered, classes, jar.read, "demo")
            extra = dict(methods)
            extra[wrapper, "register", "()V"] = [("INSTANCE",), ("?",), ("RETURN",)]
            with self.assertRaisesRegex(ValueError, "additional wrapper"):
                fabric.declarations(extra, classes, jar.read, "demo")
            extra = dict(methods)
            extra["demo/Other", "value", "()V"] = [("STATIC",), fabric.BLOCK_REG, ("POP",), ("RETURN",)]
            with self.assertRaisesRegex(ValueError, "multiple block registry"):
                fabric.declarations(extra, classes, jar.read, "demo")
            with self.assertRaisesRegex(ValueError, "service literal"):
                fabric.declarations(methods, {}, jar.read, "demo")
            with self.assertRaisesRegex(ValueError, "ambiguous declared provider"):
                fabric.declarations(methods, classes, lambda _: b"demo.P\ndemo.Q", "demo")
            with self.assertRaisesRegex(ValueError, "dynamic block table"):
                fabric.declarations(methods, classes, jar.read, "other")
            factory = methods[rows["demo:pair"]]
            for index in (3, 4, 5, 6, 9, 10, 11):
                with self.subTest(operand=index), self.assertRaises(ValueError):
                    fabric.literal(factory[:index] + [(*factory[index][:-1], "wrong")] + factory[index + 1:])

    def test_probe_keeps_factory_review_separate_from_ordinary_reasons(self):
        checked = {"demo:weak": dict(path="demo:weak", expected=dict(hardness=1., resistance=1.))}
        skipped = {"demo:custom": "not a plain item"}
        unresolved = {"demo:custom": "unknown constructor", "demo:dynamic": "unknown properties"}
        data = dict(blocks=({}, skipped), factory_strength=(checked, unresolved))
        staged = [({}, SimpleNamespace(issues={}, data={}), data)]
        entry = {"jar": self.root / "demo.jar", "port": self.root}
        with (patch("port_native.analyze_many") as analyze,
              patch("port_probe.stage_releases", return_value=staged), patch("port_materials.build")):
            reports, _ = port_materials.prepare([entry], self.root, self.root, [], [], factory_strength=True)
        analyze.assert_called_once_with([entry["jar"]], ("blocks", "factory_strength"))
        self.assertEqual(reports[0]["review"], skipped)
        self.assertEqual(reports[0]["factory_strength_review"], unresolved)
        self.assertNotIn("demo:dynamic", skipped)

    def test_provider_survives_default_and_opt_in_factory_probe(self):
        entry = {"jar": self.root / "demo.jar", "port": self.root}
        policy = {"namespace": "demo"}
        (self.root / "material-rules.json").write_text(json.dumps(policy), encoding="utf-8")
        release = SimpleNamespace(sha256="a" * 64, issues={}, data={})
        factory = dict(path="demo:crop", factory_strength=True, expected={"hardness": 1.0})
        overlap = dict(path="demo:machine", factory_strength=True, expected={"hardness": 100.0})
        data = {"blocks": ({"demo:ordinary": {"hardness": 2.0}}, {}),
                "factory_strength": ({"demo:crop": factory, "demo:machine": overlap}, {})}
        with (patch("port_native.analyze_many") as analyze,
              patch("port_probe.stage_releases", side_effect=lambda *args: [({}, release, data)]),
              patch("port_registrate.material_specs", return_value={"machine": {"hardness": 3.0}}) as materials,
              patch("port_materials.collect", side_effect=lambda _, blocks: [
                  dict(path=key, expected=value) for key, value in sorted(blocks.items())]),
              patch("port_materials.build", side_effect=lambda _, rows: [[row] for row in rows])):
            ordinary, ordinary_groups = port_materials.prepare([entry], self.root, self.root, [], [])
            analyze.assert_called_with([entry["jar"]], ("blocks",))
            extended, extended_groups = port_materials.prepare(
                [entry], self.root, self.root, [], [], factory_strength=True)
            analyze.assert_called_with([entry["jar"]], ("blocks", "factory_strength"))
            materials.assert_called_with(entry["jar"], policy, release.sha256)
            self.assertEqual(materials.call_count, 2)
            materials.return_value = {"ordinary": {"hardness": 9.0}}
            with self.assertRaisesRegex(ValueError, "duplicate native material owner"):
                port_materials.prepare([entry], self.root, self.root, [], [], factory_strength=True)
        self.assertNotIn("factory_strength_review", ordinary[0])
        self.assertEqual(extended[0]["factory_strength_review"], {})
        self.assertEqual([row["path"] for row in ordinary[0]["checks"]], ["demo:machine", "demo:ordinary"])
        self.assertEqual(extended[0]["checks"], ordinary[0]["checks"] + [factory])
        self.assertEqual(sum(line.endswith("minecraft:stone") for line in port_materials.commands(ordinary_groups)), 2)
        commands = port_materials.commands(extended_groups)
        self.assertEqual(sum(line.endswith("minecraft:stone") for line in commands), 2)
        self.assertEqual(sum(line.endswith("minecraft:dirt") for line in commands), 1)

    def test_ordinary_block_rows_keep_the_existing_factory_reader(self):
        release = SimpleNamespace(hashes={("other", fabric.FABRIC): "verified"})
        reg = object()
        ordinary = {"demo:block": {"hardness": 1.0}}
        reviewed = {"demo:other": "existing review reason"}
        default_rows, strength_rows = {"ordinary": "method"}, {"strength": "method"}
        with (patch("port_native.registration_batches", return_value=[[(release, reg)]]),
              patch("port_native.method_groups", side_effect=[iter([default_rows]), iter([strength_rows])]),
              patch("port_native.port_effects.plain_property_bindings", return_value={}),
              patch("port_native.port_blocks.analyze", return_value=(ordinary, reviewed)),
              patch("port_factory_strength.analyze", return_value=({}, reviewed)) as normal,
              patch("port_fabric_strength.analyze") as optional):
            actual = list(port_native.analyze_many(["synthetic.jar"], ("blocks", "factory_strength")))
        normal.assert_called_once_with(strength_rows, reviewed)
        optional.assert_not_called()
        self.assertEqual(actual, [(release, {"blocks": (ordinary, reviewed),
                                             "factory_strength": ({}, reviewed)})])

    def test_direct_write_audit_refuses_alias_owner_or_constant_setter(self):
        field = ("GETFIELD", "demo/PlatformImpl", "helper", "Ldemo/HelperImpl;")
        direct = ("PUTFIELD", *field[1:])
        inventory = SimpleNamespace(paths=("demo/Writer.class",))
        raw = b"helper Ldemo/HelperImpl;"
        for extra in [("PUTFIELD", "demo/Alias", *field[2:]), ("SETTER", *field[1:])]:
            rows = {("demo/Writer", "<writes>", "-"): [direct, extra]}
            with patch("port_fabric_strength.method_groups", return_value=iter([rows])):
                with self.assertRaisesRegex(ValueError, "ambiguous helper dispatch"):
                    fabric.verify_helper_writes(inventory, lambda *_: raw, field)

    def test_version_pinned_before_any_jdk_read(self):
        path = self.root / "unsupported.jar"
        for version in ["1.20.2", ">=1.20.1", ["1.20.1"], None]:
            with self.subTest(version=version):
                with zipfile.ZipFile(path, "w") as jar:
                    jar.writestr(fabric.FABRIC, json.dumps({"id": "demo", "depends": {"minecraft": version}}))
                    jar.writestr("Bad.class", b"getRegistryHelper")
                self.assertEqual(fabric.analyze(Release(path)), ({}, {fabric.FABRIC: "expected exact Minecraft 1.20.1"}))

    def test_versioned_classes_and_changed_archive_never_enter_jdk(self):
        path = self.root / "shadow.jar"
        manifest = json.dumps({"id": "demo", "depends": {"minecraft": "1.20.1"}})
        with zipfile.ZipFile(path, "w") as jar:
            jar.writestr(fabric.FABRIC, manifest)
            jar.writestr("META-INF/versions/21/demo/Blocks.class", b"unreviewed class")
        with patch("port_fabric_strength.method_groups") as read:
            self.assertEqual(fabric.analyze(Release(path)),
                             ({}, {fabric.FABRIC: "versioned class members require separate review"}))
            read.assert_not_called()
        with zipfile.ZipFile(path, "w") as jar:
            jar.writestr(fabric.FABRIC, manifest)
            jar.writestr("unrelated.txt", "original")
        original = Release(path)
        with zipfile.ZipFile(path, "w") as jar:
            jar.writestr(fabric.FABRIC, manifest)
            jar.writestr("unrelated.txt", "changed")
        with patch("port_fabric_strength.method_groups") as read:
            with self.assertRaisesRegex(ValueError, "release changed before material analysis"):
                fabric.analyze(original)
            read.assert_not_called()


if __name__ == "__main__":
    unittest.main()
