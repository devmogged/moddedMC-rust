"""Trace captured variant names without binding or loading a release."""

import zipfile
from unittest.mock import patch

import port_factories
import port_factory_variants as variants
from port_factory_item_guards import guarded_items
from port_items import Registrations, method_groups
from port_jar import Release
from port_test_fixture import JavaFixture


class CapturedVariants(JavaFixture):
    def assemble(self):
        self.compile_fixture({
            "net/minecraft/core/Registry": "public class Registry {}",
            "net/minecraft/core/DefaultedRegistry": "public class DefaultedRegistry extends Registry {}",
            "net/minecraft/core/registries/BuiltInRegistries": """
                public class BuiltInRegistries {
                    public static final net.minecraft.core.DefaultedRegistry BLOCK = null;
                    public static final net.minecraft.core.DefaultedRegistry ITEM = null;
                }""",
            "net/minecraft/resources/ResourceLocation": """
                public class ResourceLocation {
                    public static ResourceLocation fromNamespaceAndPath(String ns, String path) {
                        throw new AssertionError();
                    }
                    public String getPath() { throw new AssertionError(); }
                    public String getNamespace() { throw new AssertionError(); }
                }""",
            "trial/Shapes": """
                import java.util.ArrayList;
                import java.util.List;
                import java.util.function.Supplier;
                import net.minecraft.core.Registry;
                import net.minecraft.core.registries.BuiltInRegistries;
                import net.minecraft.resources.ResourceLocation;

                public class Shapes {
                    interface API { Names create(Registry r, String ns); }
                    interface Names {
                        <T extends Shape> Entry register(String path, Supplier<T> s);
                        java.util.Collection<Entry> getEntries();
                    }
                    interface Entry { ResourceLocation getId(); }
                    static class Style {}
                    static class Finish { Finish smooth() { throw new AssertionError(); } }
                    static Finish finish() { throw new AssertionError(); }
                    static class Shape {
                        Shape(int size, boolean dark, Style setting, Finish finish) { throw new AssertionError(); }
                        String shade;
                        String namespace;
                        public Shape recolor(ResourceLocation material) {
                            shade = material.getPath();
                            namespace = material.getNamespace();
                            return this;
                        }
                        public Object tag(String label) { shade = label; return this; }
                    }
                    static class Special extends Shape {
                        Special(int size, boolean dark, Style style, Finish finish) { super(size, dark, style, finish); }
                    }
                    static class Derived extends Shape {
                        Derived(int size, boolean dark, Style style, Finish finish) { super(size, dark, style, finish); }
                        public Object tag(String label) { return new Object(); }
                    }
                    static class Tiny extends Shape {
                        Tiny() { super(1, false, new Style(), new Finish()); }
                        Tiny(Entry ignored) { this(); }
                    }
                    static API api = null;
                    static final Names PARTS = api.create(BuiltInRegistries.BLOCK, "trial");
                    static final Names ITEMS = api.create(BuiltInRegistries.ITEM, "trial");
                    static ResourceLocation material(String key) {
                        return ResourceLocation.fromNamespaceAndPath("trial", key);
                    }
                    static Style option(int size, boolean dark) { throw new AssertionError(); }
                    static Entry part(ResourceLocation key, int size, boolean dark) {
                        return register(PARTS, key, size, dark);
                    }
                    static Entry register(Names ids, ResourceLocation key, int size, boolean dark) {
                        String id = key.getPath() + (dark ? "_dark_" : "_light_") + size;
                        Style style = option(size, dark);
                        return ids.register(id, () -> new Shape(size, dark, style, finish()).recolor(key));
                    }
                    static Entry explicit(String path, int size, boolean dark) {
                        Style style = option(size, dark);
                        return PARTS.register(path, () -> new Shape(size, dark, style, finish().smooth()));
                    }
                    static Entry decorated(String path, int size, boolean dark) {
                        Style style = option(size, dark);
                        return PARTS.<Special>register(path, () -> (Special) new Special(size, dark, style, finish()).tag("special"));
                    }
                    static Entry changed(String path, int size, boolean dark) {
                        Style style = option(size, dark);
                        return PARTS.<Derived>register(path, () -> (Derived) new Derived(size, dark, style, finish()).tag("fake"));
                    }
                    static void item(Names items, Entry holder) {
                        items.register(holder.getId().getPath(), () -> new Tiny(holder));
                    }
                    static void itemList() {
                        for (Entry holder : PARTS.getEntries()) {
                            if (NOTES.contains(holder.getId().getPath())) continue;
                            item(ITEMS, holder);
                        }
                    }
                    static Entry reference(String path) { return PARTS.<Shape>register(path, Tiny::new); }
                    static Entry noted(String path) {
                        NOTES.add(path);
                        return PARTS.<Shape>register(path, () -> new Tiny());
                    }
                    static Entry unknown(String path) {
                        ordinary.add(path);
                        return PARTS.<Shape>register(path, () -> new Tiny());
                    }
                    static final Entry TOO_EARLY = noted("early");
                    static final List<String> NOTES = new ArrayList<>();
                    static List<String> ordinary = new ArrayList<>();
                    static final Entry DIRECT_REF = reference("new_acc");
                    static final Entry NOTED = noted("marked_name");
                    static final Entry UNKNOWN = unknown("mutable_side");
                    static final Entry DECOR = decorated("accent", 6, true);
                    static final Entry SWAP = changed("swap", 6, true);
                    static final Entry LEFT = part(material("slate"), 3, false);
                    static final Entry RIGHT = part(material("slate"), 8, true);
                    static final Entry EXTRA = explicit("spare", 4, false);
                    static final Entry MISSING = part(material("absent"), 1, false);
                    static final Entry DUP1 = part(material("twin"), 7, false);
                    static final Entry DUP2 = part(material("twin"), 7, false);
                    static Entry MUTABLE = part(material("loose"), 2, true);
                    static final Entry WRONG = part(material("flint"), 1, true);
                }"""})
        jar = self.root / "trial.jar"
        with zipfile.ZipFile(jar, "w") as archive:
            for path in self.root.rglob("*.class"):
                archive.write(path, path.relative_to(self.root))
            for name in ("accent", "slate_light_3", "slate_dark_8", "spare", "swap", "twin_light_7", "loose_dark_2",
                         "new_acc", "marked_name", "mutable_side", "early"):
                archive.writestr(f"assets/trial/blockstates/{name}.json", "{}")
            archive.writestr("assets/other/blockstates/flint_dark_1.json", "{}")
        return jar

    def test_named_captures_are_separate_from_bindable_factories(self):
        report, _ = port_factories.scan(self.assemble())
        self.assertEqual(report["factories"], [])
        families = report["variant_families"]
        self.assertEqual(len(families), 6)
        rows = {row["id"]: {**site, **row} for site in families for row in site["variants"]}
        self.assertEqual(sorted(rows), ["trial:accent", "trial:marked_name", "trial:new_acc",
                                        "trial:slate_dark_8", "trial:slate_light_3", "trial:spare", "trial:swap"])
        for key in ("trial:new_acc", "trial:marked_name"):
            self.assertEqual(rows[key]["captures"], [])
            result = rows[key]["result"]
            self.assertEqual(result["flow"], "new")
            self.assertEqual(result["type"], "trial/Shapes$Tiny")
            self.assertEqual(result["assignable_to"], "trial/Shapes$Shape")
            self.assertEqual([x[0] for x in result["hierarchy"]], ["trial/Shapes$Tiny", "trial/Shapes$Shape"])
        note = rows["trial:marked_name"]["side_list_append"]
        self.assertEqual(note, dict(field=("trial/Shapes", "NOTES", "Ljava/util/List;"), argument=0))
        self.assertNotIn("side_list_append", rows["trial:new_acc"])
        guard, = report["item_guards"]
        self.assertEqual(guard["kind"], "skip_if_id_path_in_list")
        self.assertEqual(guard["caller"][:2], ("trial/Shapes", "itemList"))
        self.assertEqual(guard["block_registry"][1], "PARTS")
        self.assertEqual(guard["item_registry"][1], "ITEMS")
        self.assertEqual(guard["helper"][1], "item")
        self.assertEqual(guard["path_list"], note["field"])
        self.assertEqual(guard["matched_ids"], ["trial:marked_name"])
        self.assertNotIn("result", rows["trial:swap"])
        self.assertIn("result_review", rows["trial:swap"])
        left = rows["trial:slate_light_3"]
        self.assertEqual(left["field"], "LEFT")
        self.assertEqual(left["arguments"], ["slate", 3, False])
        self.assertEqual(left["allocation"]["then"][1], "recolor")
        self.assertEqual(left["factory"][0], "trial/Shapes")
        self.assertIn("option", left["captures"][2]["call"])
        self.assertEqual(left["captures"][2]["inputs"], [{"argument": 1}, {"argument": 2}])
        self.assertEqual(left["captures"][3], {"argument": 0})
        self.assertEqual(rows["trial:slate_dark_8"]["arguments"], ["slate", 8, True])
        self.assertNotIn("then", rows["trial:spare"]["allocation"])
        self.assertEqual([call[1] for call in rows["trial:spare"]["allocation"]["calls"]], ["finish", "smooth"])
        self.assertEqual(rows["trial:accent"]["allocation"]["argument"], "special")
        self.assertEqual(rows["trial:accent"]["allocation"]["cast"], "trial/Shapes$Special")
        direct = rows["trial:spare"]["result"]
        self.assertEqual(direct, dict(type="trial/Shapes$Shape", flow="new"))
        self.assertEqual(left["result"]["flow"], "same_receiver")
        self.assertEqual(left["result"]["type"], "trial/Shapes$Shape")
        self.assertEqual([field[1] for field in left["result"]["writes"]], ["shade", "namespace"])
        inherited = rows["trial:accent"]["result"]
        self.assertEqual(inherited["type"], "trial/Shapes$Special")
        self.assertEqual(inherited["declaration"][:2], ("trial/Shapes$Shape", "tag"))
        self.assertEqual(len(inherited["source_sha256"]), 64)
        for row in rows.values():
            self.assertTrue(row["review"])
            self.assertEqual(len(row["asset_sha256"]), 64)
            self.assertEqual(len(row["factory_source"]), 64)
            self.assertNotIn("constructor", row)
            self.assertFalse(port_factories.reviewed(row, "trial.Shapes", "register", "trial"))

    def test_versioned_receiver_members_hold_only_dependent_results(self):
        source = self.assemble()
        active = b"Manifest-Version: 1.0\r\nMulti-Release: true\r\n\r\n"
        ordinary = b"Manifest-Version: 1.0\r\nMulti-Release: false\r\n\r\n"
        per_entry = b"Manifest-Version: 1.0\n\nName: ignored\nMulti-Release: true\n\n"
        folded = b"Manifest-Version: 1.0\r\nmUlTi-ReLeAsE: tR\r\n uE\r\n\r\n"
        shape_results = {"trial:accent", "trial:slate_light_3", "trial:slate_dark_8",
                         "trial:spare", "trial:new_acc", "trial:marked_name"}
        cases = [
            ("active parent and exact class", "Shape", "25", active, shape_results),
            ("folded active exact subtype", "Special", "25", folded, {"trial:accent"}),
            ("unrelated owner", "Style", "25", active, set()),
            ("no manifest", "Shape", "25", None, set()),
            ("ordinary manifest", "Shape", "25", ordinary, set()),
            ("named manifest section", "Shape", "25", per_entry, set()),
            ("inactive version directory", "Shape", "025", active, set()),
            ("pre-multi-release directory", "Shape", "8", active, set()),
        ]
        with zipfile.ZipFile(source) as canonical:
            for i, (label, klass, version, manifest, held) in enumerate(cases):
                with self.subTest(case=label):
                    jar = self.root / f"receiver-version-{i}.jar"
                    member = f"trial/Shapes${klass}.class"
                    with zipfile.ZipFile(jar, "w") as archive:
                        for name in canonical.namelist():
                            archive.writestr(name, canonical.read(name))
                        # An authored byte-for-byte class copy models alternate selection.
                        # Nothing from either archive is loaded or executed as Java.
                        archive.writestr(f"META-INF/versions/{version}/{member}", canonical.read(member))
                        if manifest is not None:
                            archive.writestr("META-INF/MANIFEST.MF", manifest)
                    report, _ = port_factories.scan(jar)
                    rows = {row["id"]: {**family, **row} for family in report["variant_families"]
                            for row in family["variants"]}
                    self.assertEqual(rows.keys(), shape_results | {"trial:swap"})
                    for key in shape_results:
                        self.assertIn("allocation", rows[key])
                        self.assertEqual("result" in rows[key], key not in held, key)
                        if key in held:
                            self.assertIn("result_review", rows[key])
                    self.assertNotIn("result", rows["trial:swap"])
                    self.assertEqual(report["factories"], [])

    def test_only_exact_argument_flow_and_verified_bootstrap_sites_count(self):
        reader = Registrations()
        reader.markers = (b"trial/Shapes",)
        release = Release(self.assemble(), reader, normalize=False)
        methods = next(method_groups([reader], "--tables"))
        index = next(method_groups([reader], "--factory-variants"))
        owner = "trial/Shapes"
        wrapper, = (k for k in methods if k[:2] == (owner, "register"))
        self.assertIn(("?",), methods[wrapper])  # Ordinary readers cannot infer a computed key.
        self.assertNotIn("JOIN", {op[0] for code in methods.values() for op in code})

        def check(edited=methods, sites=index):
            with patch.object(variants, "method_groups", return_value=iter([sites])):
                groups = variants.variant_families(reader, edited, release.hashes)
                return {r["id"] for group in groups for r in group["variants"]}

        good = {"trial:slate_light_3", "trial:slate_dark_8"}
        self.assertTrue(good.issubset(check()))
        for method, role, swap in (
            ("material", "STRING", ("STRING", "other")),
            ("material", "INVOKESTATIC", ("INVOKESTATIC", "trial/Shapes", "alias", "(I)I")),
            ("part", "GETSTATIC", ("GETSTATIC", owner, "OTHER", "Ltrial/Shapes$Names;")),
            ("register", "IFEQ", ("IFEQ", "1")),
            ("register", "GOTO", ("GOTO", "999")),
            ("register", "INVOKESTATIC", ("INVOKESTATIC", owner, "key", "(IZ)Ljava/lang/String;")),
            ("register", "INVOKEVIRTUAL", ("INVOKEVIRTUAL", "trial/Wrong", "getPath", "()Ljava/lang/String;")),
            ("register", "INVOKEINTERFACE", ("INVOKEINTERFACE", "trial/Wrong", "register", "()V")),
            ("register", "LAMBDA", ("LAMBDA", "get", "()Ljava/util/function/Supplier;", "STATIC", owner, "x", "()V")),
            ("<clinit>", "RETURN", ("GOTO", "0")),
            ("<clinit>", "INVOKEINTERFACE", ("INVOKEINTERFACE", "trial/API", "create", "()V")),
        ):
            key, = (k for k in methods if k[:2] == (owner, method))
            body = [swap if op[0] == role else op for op in methods[key]]
            self.assertNotEqual(body, methods[key])
            with self.subTest(method=method, role=role):
                self.assertTrue(good.isdisjoint(check({**methods, key: body})))

        for role, replacement in (("JOIN", ("(I)Ljava/lang/String;", "$$$")),
                                  ("JOIN", ("(Ljava/lang/String;Ljava/lang/String;I)Ljava/lang/String;", "$")),
                                  ("GET", ("()Ljava/lang/Object;",))):
            body = [(*op[:2], *replacement) if op[0] == role else op for op in index[wrapper]]
            self.assertNotEqual(body, index[wrapper])
            with self.subTest(role=role):
                self.assertTrue(good.isdisjoint(check(sites={**index, wrapper: body})))

        good_sites = variants.variant_families(reader, methods, release.hashes)
        self.assertEqual(len(guarded_items(good_sites, methods, release.hashes)), 1)
        for family in good_sites:
            if "side_list_append" in family:
                variant, = family["variants"]
                variant["arguments"] = ["different_name"]
        conditional, = guarded_items(good_sites, methods, release.hashes)
        self.assertEqual(conditional["matched_ids"], [])
        key, = (k for k in methods if k[:2] == (owner, "itemList"))
        code = methods[key]
        case = {
            "mask": ("GETSTATIC", owner, "NOTES", "Ljava/util/List;"),
            "destination": ("GETSTATIC", owner, "ITEMS", "Ltrial/Shapes$Names;"),
            "selector": ("INVOKEINTERFACE", "java/util/List", "contains", "(Ljava/lang/Object;)Z"),
        }
        for label, before in case.items():
            self.assertIn(before, code)
            changed = [("GETSTATIC", owner, "OTHER", "Ljava/util/List;") if x == before else x for x in code]
            with self.subTest(guard=label):
                self.assertEqual(guarded_items(good_sites, {**methods, key: changed}, release.hashes), [])
        at = code.index(case["selector"]) + 1
        cond, pc = code[at]
        bypassed = [*code[:at], ("IFNE" if cond == "IFEQ" else "IFEQ", pc), *code[at + 1:]]
        self.assertEqual(guarded_items(good_sites, {**methods, key: bypassed}, release.hashes), [])

        factory, = (k for k in methods if k[0] == owner and k[1].startswith("lambda$register$"))
        for op in (("GOTO", "2"), ("?",), ("CHECKCAST", "trial/Wrong")):
            body = [*methods[factory][:-1], op, ("ARETURN",)]
            with self.subTest(op=op):
                self.assertTrue(good.isdisjoint(check({**methods, factory: body})))
