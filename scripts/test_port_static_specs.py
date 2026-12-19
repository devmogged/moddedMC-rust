"""Prove static Forge-family specification builders and exact trade flag reads."""

import copy
import zipfile

import port_hooks
import port_plan
import port_settings
from port_test_fixture import JavaFixture


SPEC = """
public class Spec {
    public static class ConfigValue<T> {}
    public static class IntValue extends ConfigValue<Integer> {}
    public static class BooleanValue { public boolean get() { throw new AssertionError(); } }
    public static class Builder {
        public Builder() { throw new AssertionError(); }
        public Builder push(String path) { throw new AssertionError(); }
        public Builder pop() { throw new AssertionError(); }
        public Builder comment(String line) { throw new AssertionError(); }
        public Builder comment(String... lines) { throw new AssertionError(); }
        public Builder translation(String key) { throw new AssertionError(); }
        public Builder worldRestart() { throw new AssertionError(); }
        public BooleanValue define(String key, boolean value) { throw new AssertionError(); }
        public IntValue defineInRange(String key, int value, int min, int max) { throw new AssertionError(); }
        public Spec.ConfigValue<java.util.List<? extends String>> defineListAllowEmpty(String key, java.util.List<String> vals,
             java.util.function.Supplier<String> supplier, java.util.function.Predicate<Object> valid) { throw new AssertionError(); }
        public Spec build() { throw new AssertionError(); }
    }
}"""
OPTIONS = """
import ImportPath;
import ImportPath.*;
class Options {
    static final Builder ROOT = new Builder();
    static final Spec SPEC;
    static final BooleanValue TRADE_SWITCH;
    static final IntValue RADIUS;
    static {
        ROOT.push("Merchant options");
        TRADE_SWITCH = ROOT.comment("Add offers? Server only!").define("enableTrading", true);
        ROOT.push("Search");
        RADIUS = ROOT.translation("demo.radius").defineInRange("radius", 3, 0, 8);
        ROOT.pop();
        ROOT.pop();
        SPEC = ROOT.build();
    }
    static boolean computed() { throw new AssertionError(); }
    static Builder other() { throw new AssertionError(); }
}
class Merchant {
    @net.neoforged.bus.api.SubscribeEvent
    void add(net.neoforged.neoforge.event.village.VillagerTradesEvent event) {
        if (Options.TRADE_SWITCH.get()) throw new AssertionError();
    }
}
"""
POLICY = {
    "TRADE_SWITCH": {"path": ["Merchant options", "enableTrading"], "rule": ["bool"]},
    "RADIUS": {"path": ["Merchant options", "Search", "radius"], "rule": ["u8", 0, 8]},
}


class StaticSpecTest(JavaFixture):
    def archive(self, variants):
        files = {"net/neoforged/bus/api/SubscribeEvent": "public @interface SubscribeEvent {}",
                 "net/neoforged/neoforge/event/village/VillagerTradesEvent": "public class VillagerTradesEvent {}"}
        for i, spec in enumerate(port_settings.SPECS):
            name = spec.split("/")[-1]
            files[spec] = SPEC.replace("Spec", name)
            for variant, source in variants.items():
                if variant != "shop":
                    for field in ("ROOT", "SPEC", "TRADE_SWITCH", "RADIUS", "LIST"):
                        source = source.replace(field, field + "_" + variant.upper())
                files[f"demo{i}/{variant}/Options"] = source.replace("Spec", name).replace("ImportPath", spec.replace("/", "."))
        self.compile_fixture(files)
        path = self.root / "profiles.jar"
        with zipfile.ZipFile(path, "w") as jar:
            jar.writestr("fabric.mod.json", '{"id":"example"}')
            for file in self.root.glob("demo*/*/*.class"):
                jar.write(file, file.relative_to(self.root))
        return path

    def test_fields_and_section_paths_are_independent_identities(self):
        jar = self.archive({"shop": OPTIONS})
        report = port_settings.scan(jar)
        hooks, = port_hooks.report([dict(port=str(self.root), jar=str(jar))])["releases"]
        for i, spec in enumerate(port_settings.SPECS):
            owner = f"demo{i}/shop/Options"
            with self.subTest(owner=owner):
                self.assertIn(owner, report["owners"])
                selected = port_settings.select(report, dict(owner=owner, static_specs=POLICY))
                self.assertEqual(selected["TRADE_SWITCH"]["defaults"], [True])
                self.assertEqual(selected["RADIUS"]["config_path"], POLICY["RADIUS"]["path"])
                self.assertIn(b"const RADIUS: u8 = 3;", port_settings.module(selected))
                site, = [entry for key, entry in port_plan.setting_read_plan(hooks, selected)
                         if key.startswith(f"demo{i}/shop/Merchant.add(")]
                field = f"{owner}.TRADE_SWITCH:L{spec}$BooleanValue;"
                self.assertEqual(site["native_fields"], {field: "TRADE_SWITCH"})
                self.assertEqual(site["config_paths"], {field: POLICY["TRADE_SWITCH"]["path"]})
                self.assertEqual(site["operations"], ["moddedmc:villager_trades.register"])
                self.assertEqual((site["activity"], site["evidence"], site["checks"]), ("unknown", "unobserved", []))
                changed = copy.deepcopy(selected)
                changed["TRADE_SWITCH"]["config_path"][-1] = "redirected"
                with self.assertRaisesRegex(ValueError, "reclassified"):
                    port_settings.check_update(selected, changed)
                for key, update in (("TRADE_SWITCH", {"path": ["Merchant options", "TRADE_SWITCH"]}),
                                    ("RADIUS", {"path": ["Search", "radius"]}),
                                    ("RADIUS", {"rule": ["u8", 0, 9]})):
                    with self.subTest(field=key, change=update), self.assertRaises(ValueError):
                        field = dict(POLICY[key], **update)
                        port_settings.select(report, dict(owner=owner, static_specs={key: field}))
                with self.assertRaises(ValueError):
                    port_settings.select(report, dict(owner=owner, values={"TRADE_SWITCH": ["bool"]}))

    def test_unknown_code_never_bootstraps_a_partial_spec(self):
        variants = {
            "factory": OPTIONS.replace("= new Builder()", "= other()"),
            "dynamic": OPTIONS.replace('Trading", true', 'Trading", computed()'),
            "badKey": OPTIONS.replace('Trading", true', 'Trading.", true'),
            "varargs": OPTIONS.replace('"Add offers? Server only!"', '"Add offers?", "Server only!"'),
            "restart": OPTIONS.replace('.define("enableTrading",', '.worldRestart().define("enableTrading",'),
            "wrong": OPTIONS.replace('ROOT.translation', 'other().translation'),
            "mutable": OPTIONS.replace('final IntValue RADIUS', 'IntValue RADIUS'),
            "duplicate": OPTIONS.replace('ROOT.push("Search");', '').replace('ROOT.pop();', '', 1)
                                .replace('"radius", 3', '"enableTrading", 3'),
            "range": OPTIONS.replace('"radius", 3', '"radius", 9'),
            "path": OPTIONS.replace('ROOT.pop();', '', 1),
            "dotted": OPTIONS.replace('"Merchant options"', '"Merchant.options"'),
            "overlap": OPTIONS.replace('"Search"', '"enableTrading"'),
            "extra": OPTIONS.replace('ROOT.pop();', 'computed(); ROOT.pop();', 1),
            "unbuilt": OPTIONS.replace("ROOT.build()", "null"),
            "replaced": OPTIONS.replace("ROOT.build()", "other().build()"),
            "branched": OPTIONS.replace('ROOT.push("Search");', 'if (computed()) ROOT.push("Search");'),
        }
        scan = port_settings.scan(self.archive(variants))
        for i in range(len(port_settings.SPECS)):
            for variant in variants:
                owner = f"demo{i}/{variant}/Options"
                with self.subTest(owner=owner), self.assertRaises(ValueError):
                    key = "TRADE_SWITCH_" + variant.upper()
                    port_settings.select(scan, dict(owner=owner, static_specs={key: POLICY["TRADE_SWITCH"]}))

    def test_startup_scalar_bindings_keep_signed_values_and_exact_paths(self):
        source = OPTIONS.replace("static final IntValue RADIUS;", "static IntValue RADIUS;").replace(
            'defineInRange("radius", 3, 0, 8)', 'defineInRange("radius", -1, -1, 8)')
        scan = port_settings.scan(self.archive({"shop": source}))
        for i in range(len(port_settings.SPECS)):
            owner = f"demo{i}/shop/Options"
            binding = {"path": ["Merchant options", "Search", "radius"], "rule": ["i32", -1, 8]}
            chosen = port_settings.select(scan, {"owner": owner, "startup_scalars": {"RADIUS": binding}})
            self.assertEqual(chosen["RADIUS"]["defaults"], [-1])
            self.assertEqual(chosen["RADIUS"]["config_path"], binding["path"])
            rust = port_settings.module(chosen)
            self.assertIn(b"const RADIUS: StartupScalar<i32>", rust)
            self.assertIn(b'key: "radius",', rust)
            self.assertIn(b"default: -1,", rust)
            self.assertIn(b"bounds: Some((-1, 8)),", rust)
            policy = {"owner": owner, "startup_reader": "toml", "startup_scalars": {"RADIUS": binding}}
            shared = port_settings.module(port_settings.select(scan, policy))
            self.assertIn(b"use moddedmc_startup_settings::StartupScalar;", shared)
            self.assertNotIn(b"struct StartupScalar", shared)
            self.assertEqual(shared.split(b"const RADIUS:")[1], rust.split(b"const RADIUS:")[1])
            for policy in (dict(policy, startup_reader="other"), {"owner": owner, "startup_reader": "toml"}):
                with self.assertRaisesRegex(ValueError, "TOML startup reader"):
                    port_settings.select(scan, policy)
            with self.assertRaisesRegex(ValueError, "review"):
                port_settings.select(scan, {"owner": owner, "startup_scalars": {
                    "RADIUS": dict(binding, rule=["u8", -1, 8])
                }})

    def test_startup_helper_proves_the_scope_without_emitting_list_logic(self):
        source = OPTIONS.replace("static final Spec SPEC;", "static Spec SPEC;").replace(
            "static final BooleanValue TRADE_SWITCH;", "static BooleanValue TRADE_SWITCH;").replace(
            "static final IntValue RADIUS;", "static IntValue RADIUS;\n    static Spec.ConfigValue<java.util.List<? extends String>> LIST;"
        ).replace("    static {", "    static { install(); }\n    private static void install() {").replace(
            '        ROOT.push("Search");', '''
        java.util.List<String> once = java.util.Arrays.asList("example:stone", "example:sand");
        LIST = ROOT.defineListAllowEmpty("ignored", once, () -> "", entry -> entry instanceof String);
        ROOT.push("Search");'''
        )
        variants = {
            "shop": source,
            "escape": source.replace('() -> ""', '() -> computed() ? "a" : "b"'),
            "late": source.replace("static boolean computed()", "static void reset() { RADIUS = null; }\n    static boolean computed()"),
            "reentry": source.replace("static boolean computed()", 'static void reopen() { ROOT.push("other"); install(); }\n    static boolean computed()'),
            "handle": source.replace("static boolean computed()", "static Runnable expose() { return Options::install; }\n    static boolean computed()"),
        }
        scan = port_settings.scan(self.archive(variants))
        for i in range(len(port_settings.SPECS)):
            wanted = dict(path=["Merchant options", "Search", "radius"], rule=["i32", 0, 8])
            selected = port_settings.select(scan, {
                "owner": f"demo{i}/shop/Options", "startup_scalars": {"RADIUS": wanted},
            })
            self.assertEqual(set(selected), {"RADIUS"})
            self.assertEqual(selected["RADIUS"]["defaults"], [3])
            for bad in ("escape", "late", "reentry", "handle"):
                with self.subTest(bad=bad), self.assertRaises(ValueError):
                    port_settings.select(scan, {
                        "owner": f"demo{i}/{bad}/Options", "startup_scalars": {"RADIUS_" + bad.upper(): wanted},
                    })

    def test_boxed_constructor_emits_its_nesting_and_ignores_unreviewed_methods(self):
        instance = """
import ImportPath;
import ImportPath.*;
class Options {
    final Spec.ConfigValue<Integer> heaterRate;
    final Spec.ConfigValue<Integer> remoteRange;
    Options(Builder builder) {
        builder.push("Motor settings");
        this.heaterRate = builder.comment("Normal heat output").defineInRange("heatOutput", 30, 0, 600);
        builder.pop();
        this.remoteRange = builder.defineInRange("remoteRange", -1, -1, 5000);
    }
}
"""
        escaped = instance.replace(
            'builder.push("Motor settings");',
            'builder.push("Motor settings"); redirect(builder);',
        ).replace(
            "    Options(Builder builder) {",
            '    static void redirect(Builder builder) { builder.pop().push("Hidden"); }\n'
            "    Options(Builder builder) {",
        ).replace("heaterRate", "redirectedHeaterRate").replace("remoteRange", "redirectedRemoteRange")
        scan = port_settings.scan(self.archive({"shop": instance, "redirected": escaped}))
        for i in range(len(port_settings.SPECS)):
            owner = f"demo{i}/shop/Options"
            binding = {"path": ["Motor settings", "heatOutput"], "rule": ["i32", 0, 600]}
            with self.subTest(spec=owner), self.assertRaisesRegex(ValueError, "builder receiver"):
                port_settings.select(scan, {
                    "owner": f"demo{i}/redirected/Options",
                    "startup_scalars": {"redirectedHeaterRate": binding},
                })
            chosen = port_settings.select(scan, {"owner": owner, "startup_scalars": {"heaterRate": binding}})
            self.assertEqual(chosen["heaterRate"]["defaults"], [30])
            rust = port_settings.module(chosen)
            self.assertIn(b'key: "heatOutput",', rust)
            self.assertIn(b'section: &["Motor settings"],', rust)
            with self.assertRaisesRegex(ValueError, "review exact"):
                port_settings.select(scan, {"owner": owner, "startup_scalars": {
                    "heaterRate": dict(binding, path=["Other", "heatOutput"])
                }})
