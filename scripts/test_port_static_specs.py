"""Prove static Forge-family specification builders and exact trade flag reads."""

import copy
import zipfile

import port_hooks
import port_plan
import port_settings
from port_test_fixture import JavaFixture


SPEC = """
public class Spec {
    public static class IntValue {}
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
                    for field in ("ROOT", "SPEC", "TRADE_SWITCH", "RADIUS"):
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
