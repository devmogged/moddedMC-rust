"""Exercise class-file extraction, migration guards and live settings fixtures."""

import io
import json
import zipfile
import unittest
from contextlib import redirect_stdout

import port_batch
import port_modules
import port_settings
import port_settings_probe
from port_test_fixture import JavaFixture

SPEC = """
public class ModConfigSpec {
    public static class IntValue {}
    public static class BooleanValue {}
    public static class ConfigValue<T> {}
    public static class DoubleValue extends ConfigValue<Double> {}
    public static class Builder {
        public <T> ConfigValue<T> define(String key, T value) { throw new AssertionError(); }
        public Builder comment(String s) { return this; }
        public Builder comment(String... s) { return this; }
        public Builder translation(String s) { return this; }
        public IntValue defineInRange(String key, int value, int min, int max) { throw new AssertionError(); }
        public DoubleValue defineInRange(String key, double value, double min, double max) { throw new AssertionError(); }
        public BooleanValue define(String key, boolean value) { throw new AssertionError(); }
        public Builder push(String s) { return this; }
        public Builder pop() { return this; }
        public ModConfigSpec build() { throw new AssertionError(); }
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


class StressRegistrationsTest(unittest.TestCase):
    def test_stationary_constructor_tracks_properties_through_typed_literal_arguments(self):
        import port_registrate as r
        props = "Lnet/minecraft/world/level/block/state/BlockBehaviour$Properties;"
        block = "fixture/Clock"
        sig = f"({props})L{block};"
        make = ("LAMBDA","apply","-", "STATIC",block,"make",sig)
        for types, operands in [("Z"+props, [("INT","0"),("LOAD","0")]),
                                (props+"I", [("LOAD","0"),("INT","9")])]:
            body = [("STATIC",),("NEW",block),("DUP",),*operands,
                    ("INVOKESPECIAL",block,"<init>",f"({types})V"),("ARETURN",)]
            self.assertEqual(r.kinetic_factory({(block,"make",sig):body},make),block)
        for operand in [("INT","2"),("LOAD","1"),("GETSTATIC","fixture/Clock","flag","Z")]:
            body = [("STATIC",),("NEW",block),("DUP",),operand,("LOAD","0"),
                    ("INVOKESPECIAL",block,"<init>",f"(Z{props})V"),("ARETURN",)]
            with self.assertRaises(ValueError):
                r.kinetic_factory({(block,"make",sig):body},make)

    def test_placement_cannot_treat_a_different_getter_or_branch_as_a_motor(self):
        import port_registrate as r
        cls = "fixture/Directional"
        pref = ("INVOKEVIRTUAL",cls,"getPreferredFacing",r._PREF)
        self.assertEqual(r.placement_words([pref,("IFNULL","9")],cls,r._OWN,"FACING"),
                         "preferred IFNULL:9")
        for bad in [(pref[0],cls,"getPreferredFacing","()V"),
                    (pref[0],"fixture/Foreign",*pref[2:]),
                    ("INVOKESPECIAL",*pref[1:])]:
            self.assertNotEqual(r.placement_words([bad],cls,r._OWN,"FACING"),"preferred")
        with self.assertRaisesRegex(ValueError, "neighbor query"):
            r.preferred_source({(r._OWN,"getPreferredFacing",r._PREF):
                                [("INSTANCE",),("ACONST_NULL",),("ARETURN",)]},
                               r._OWN,"getPreferredFacing","directions")

    def test_stationary_shaft_keeps_signed_faces_and_refuses_opaque_state(self):
        import port_registrate as r
        cls, base = "fixture/Crank", r._KBASE + "DirectionalKineticBlock"
        field_type = f"L{r._PROPS}DirectionProperty;"
        f = ("GETSTATIC",cls,"FACING",field_type)
        axis_key, face_key = (cls,"getRotationAxis",r._AXIS_DESC), (cls,"hasShaftTowards",r._FACE_DESC)
        methods = {(cls,"<type>",base): [], (base,"<fields>","-"): [("STATIC","FACING",field_type)],
                   (base,"<clinit>","()V"): [("STATIC",),("GETSTATIC",r._PROPS+"BlockStateProperties","FACING",field_type),
                                            ("PUTSTATIC",base,"FACING",field_type),("RETURN",)],
                   axis_key: [("INSTANCE",),("LOAD","1"),f,r._GET_VALUE,("CHECKCAST",r._DIR),r._GET_AXIS,("ARETURN",)]}
        def predicate(operands):
            n = len(operands)
            return [("INSTANCE",),*operands,("IF_ACMPNE",str(n+3)),("INT","1"),("GOTO",str(n+4)),("INT","0"),("IRETURN",)]
        read = [("LOAD","3"),f,r._GET_VALUE]
        both = [("LOAD","4"),r._GET_AXIS,*read,("CHECKCAST",r._DIR),r._GET_AXIS]
        only = [("LOAD","4"),*read]
        back = [*only,("CHECKCAST",r._DIR),("INVOKEVIRTUAL",r._DIR,"getOpposite",f"()L{r._DIR};")]
        for ops, expected in ((only,[1,2,4,8,16,32]),(back,[2,1,8,4,32,16]),(both,[3,3,12,12,48,48])):
            prop, profile = r.shaft_profile({**methods,face_key:predicate(ops)},cls)
            self.assertEqual(prop,"FACING")
            self.assertEqual(list(profile),list(zip([1,1,2,2,0,0],expected)))
        front = predicate(only)
        for changed in ({face_key:predicate([("LOAD","1"),*read])},
                        {face_key:[*front[:-5],("IF_ACMPNE","5"),*front[-4:]]},
                        {(cls,"<mutable-properties>","-"):[("MUTABLE","FACING",field_type)]},
                        {(cls,"<fields>","-"):[("STATIC","FACING",field_type)]},
                        {(base,"<clinit>","()V"):[("STATIC",),("RETURN",)]}):
            with self.subTest(delta=changed), self.assertRaises(ValueError):
                r.shaft_profile({**methods,face_key:front,**changed},cls)

    def test_stationary_factory_follows_single_allocated_variant(self):
        import port_registrate as r
        block, owner = "fixture/Device", "fixture/Registration"
        p = "Lnet/minecraft/world/level/block/state/BlockBehaviour$Properties;"
        k = (owner,"variant",f"({p})L{block};")
        factory = ("LAMBDA","apply","()LFactory;","STATIC",*k)
        body = [("STATIC",),("NEW",block),("DUP",),("LOAD","0"),("INT","2"),
                ("INVOKESPECIAL",block,"<init>",f"({p}I)V"),("ARETURN",)]
        self.assertEqual(r.kinetic_factory({k:body},factory),block)
        for bad in (body[:4]+[("GOTO","5")]+body[4:], body[:1]+[("NEW","fixture/Other")]+body[2:],
                    body[:-1]+[("POP",),("ACONST_NULL",),("ARETURN",)]):
            with self.subTest(bad=bad), self.assertRaises(ValueError):
                r.kinetic_factory({k:bad},factory)

    def test_one_registered_machine_and_no_nearby_or_computed_defaults(self):
        import port_registrate as r
        owner = "fixtures/Blocks"
        block = ("INVOKEVIRTUAL", r.REGISTRATE, "block",
                 f"(Ljava/lang/String;L{r.API}/util/nullness/NonNullFunction;)L{r.BLOCK_BUILDER};")
        ctor = ("LAMBDA", "apply", f"()L{r.API}/util/nullness/NonNullFunction;", "CONSTRUCTOR",
                "fixtures/Machine", "<init>", "()V")
        transform = ("INVOKESTATIC", r.STRESS_SETTINGS, "setImpact", f"(D)L{r.API}/util/nullness/NonNullUnaryOperator;")
        start = [("STATIC",), ("STRING", "press"), ctor, block]
        end = [r.BLOCK_TRANSFORM, ("CHECKCAST", r.BLOCK_BUILDER), r.BLOCK_REGISTER,
               ("PUTSTATIC", owner, "PRESS", r.BLOCK_ENTRY), ("RETURN",)]
        def read(middle):
            return r.stress_rows({(owner, "<clinit>", "()V"): start + middle + end},
                                 {"owner":owner, "source":"create_settings", "blocks":["press"]})
        self.assertEqual(read([("DOUBLE","8.0"), transform]), {"press":("impact",8.0)})
        for body in [[("DOUBLE","8.0"), ("INVOKESTATIC",owner,"dynamic","()D"), transform],
                     [("DOUBLE","4.0"), transform, r.BLOCK_TRANSFORM, ("DOUBLE","8.0"), transform],
                     [("POP",), ("DOUBLE","8.0"), transform], [("DOUBLE","8.0"), transform, ("POP",)],
                     [("GETSTATIC",owner,"OTHER",f"L{r.BLOCK_BUILDER};"), ("DOUBLE","8.0"), transform]]:
            with self.subTest(body=body), self.assertRaises(ValueError):
                read(body)

    def test_nested_helper_binds_only_its_real_returned_builder(self):
        import port_registrate as r
        head, helper = "fixture/Registry", "fixture/Shared"
        bb = f"L{r.BLOCK_BUILDER};"
        operator = f"L{r.API}/util/nullness/NonNullUnaryOperator;"
        function = f"L{r.API}/util/nullness/NonNullFunction;"
        ctor = ("LAMBDA","apply","()"+function,"CONSTRUCTOR","fixture/Press","<init>","()V")
        factory = (helper,"modelled","()"+operator)
        callback = (helper,"apply",f"({bb}){bb}")
        nested = (helper,"shared",f"({bb}){bb}")
        room = { (head,"<clinit>","()V"): [
            ("STATIC",),("STRING","press"),ctor,("INVOKEVIRTUAL",r.REGISTRATE,"block",
             f"(Ljava/lang/String;{function}){bb}"),("INVOKESTATIC",*factory),r.BLOCK_TRANSFORM,
            ("CHECKCAST",r.BLOCK_BUILDER),r.BLOCK_REGISTER,("PUTSTATIC",head,"PRESS",r.BLOCK_ENTRY),("RETURN",)],
            factory:[("STATIC",),("LAMBDA","apply","()"+operator,"STATIC",*callback),("ARETURN",)],
            callback:[("STATIC",),("LOAD","0"),("INVOKESTATIC",*nested),("ARETURN",)]}
        rule = {"owner":head,"source":"create_settings","helpers":{helper:["modelled"]},"blocks":["press"]}
        zero = ("INVOKESTATIC",r.STRESS_SETTINGS,"setNoImpact","()"+operator)
        def read(body):
            room[nested]=[("STATIC",),*body,("ARETURN",)]
            return r.stress_rows(room,rule)
        ok = [("LOAD","0"),zero,r.BLOCK_TRANSFORM,("CHECKCAST",r.BLOCK_BUILDER)]
        self.assertEqual(read(ok),{"press":("impact",0.0)})
        for ops in [[("GOTO","20"),*ok], [*ok,("LOAD","0")],
                    [("LOAD","0"),("POP",),("GETSTATIC",head,"OTHER",bb),*ok[1:]],
                    [("LOAD","0"),("INVOKESTATIC",*nested)],
                    [("LOAD","0"),("INVOKESTATIC",helper,"replace",f"({bb}){bb}"),*ok[1:]]]:
            with self.subTest(ops=ops), self.assertRaises(ValueError):
                read(ops)

    def test_supplier_preserves_own_field_and_float_divisor(self):
        import port_registrate as r
        owner, machine = "fixtures/Blocks", "fixtures/Mill"
        cb = ("LAMBDA","accept",f"()L{r.API}/util/nullness/NonNullConsumer;","STATIC",owner,"install",f"(L{machine};)V")
        fn = ("LAMBDA","getAsDouble","()"+r.SUPPLIER,"STATIC",owner,"value","()D")
        spec = "net/neoforged/neoforge/common/ModConfigSpec$IntValue"
        impl = [("STATIC",),("GETSTATIC",r.STRESS_API,"IMPACTS",f"L{r.REGISTRY};"),("LOAD","0"),fn,
                ("INVOKEINTERFACE",r.REGISTRY,"register","(Ljava/lang/Object;Ljava/lang/Object;)V"),("RETURN",)]
        read = [("STATIC",),("GETSTATIC","fixtures/Settings","MAX",f"L{spec};"),
                ("INVOKEVIRTUAL",spec,"get","()Ljava/lang/Object;"),("CHECKCAST","java/lang/Integer"),
                ("INVOKEVIRTUAL","java/lang/Integer","intValue","()I")]
        methods = {cb[4:]:impl}
        def apply(ops):
            methods[fn[4:]] = read+ops+[("DRETURN",)]
            return r.stress_callback(methods,owner,cb,machine)
        self.assertEqual(apply([("I2D",)]), ("impact",("fixtures/Settings","MAX",None)))
        self.assertEqual(apply([("I2F",),("FLOAT","256.0"),("FDIV",),("F2D",)]),
                         ("impact",("fixtures/Settings","MAX",256.0)))
        with self.assertRaises(ValueError):
            apply([("I2F",),("FLOAT","0.0"),("FDIV",),("F2D",)])
        impl[2] = ("LOAD","1")
        self.assertIsNone(apply([("I2D",)]))


class StartupBindingTest(unittest.TestCase):
    def test_native_fields_prove_scalar_sources_order_and_safe_conversion(self):
        def option(kind, default, bounds):
            return dict(group=None, types=[kind], defaults=[default], bounds=bounds,
                        keys=["capacity"], startup=True, startup_reader="toml", config_path=["fluids", "capacity"])
        chosen = {"firstTier": option("i32", 1, [1, 2147483647]),
                  "secondTier": option("i32", 2, [1, 2147483647]),
                  "signed": option("i32", 0, [-1, 2147483647]),
                  "double": option("f64", 1.5, [0., 1.7976931348623157e308])}
        policies = {
            "tier_capacity": {"type": "i64", "source": ["firstTier", "secondTier"]},
            "scale": {"type": "f32", "source": "double"},
        }
        rust = port_settings.module(chosen, startup_bindings=policies)
        self.assertIn(b"tier_capacity: [i64; 2]", rust)
        self.assertLess(rust.index(b"FIRST_TIER.or_default"), rust.index(b"SECOND_TIER.or_default"))
        self.assertIn(b"DOUBLE.or_default(root).min(f64::from(f32::MAX)) as f32", rust)
        for bad in (
            {"type": "usize", "source": "signed"},
            {"type": "i32", "source": "typo"},
            {"type": "u16", "source": "firstTier"},
            {"type": "i64", "source": ["firstTier", "double"]},
            {"type": "i32", "source": ["firstTier", "firstTier"]},
        ):
            with self.assertRaises(ValueError):
                port_settings.module(chosen, startup_bindings={"field": bad})


class StartupPathsTest(unittest.TestCase):
    def test_catnip_groups_preserve_order_and_reject_unbound_transitions(self):
        p = port_settings
        owner, root = "test/Options", "kinetics"
        group = p.CATNIP + "$ConfigGroup"
        declaration = f"(I{p.STRING}[{p.STRING})L{group};"
        def add(depth, name, field):
            return [("LOAD", "0"), ("LOAD", "0"), ("INT", str(depth)), ("STRING", name),
                    ("INT", "0"), ("ARRAY", "java/lang/String"),
                    ("INVOKEVIRTUAL", owner, "group", declaration),
                    ("PUTFIELD", owner, field, f"L{group};")]

        plain = ("PUTFIELD", owner, "flat", p.CATNIP_INT)
        child = ("PUTFIELD", owner, "max", p.CATNIP_INT)
        deep = ("PUTFIELD", owner, "routed", p.CATNIP_BOOL)
        sibling = ("PUTFIELD", owner, "move", p.CATNIP_BOOL)
        code = [("INSTANCE",), plain, *add(1, "first", "first"),
                child, *add(2, "nested", "inner"), deep,
                *add(1, "last", "last"), sibling, ("RETURN",)]
        fields = {op[2]: op[3] for op in code if op[0] == "PUTFIELD"}
        self.assertEqual(p.catnip_paths(code, owner, root, fields), {
            "flat": ["kinetics"], "max": ["kinetics", "first"],
            "routed": ["kinetics", "first", "nested"], "move": ["kinetics", "last"],
        })
        for broken in (
            [("INSTANCE",), *add(2, "jump", "jump"), child],
            [("INSTANCE",), *add(0, "escape", "escape"), child],
            [("INSTANCE",), *add(1, "first", "first")[:-1], child],
            [("INSTANCE",), *add(1, "first", "first"), *add(1, "first", "last"), sibling],
        ):
            with self.subTest(broken=broken), self.assertRaises(ValueError):
                p.catnip_paths(broken, owner, root, fields | {op[2]: op[3] for op in broken if op[0] == "PUTFIELD"})

    def test_reviewed_paths_generate_the_same_bounded_values_in_the_first_boot_template(self):
        import tomllib
        def setting(path, default, *, template_only=False):
            return dict(group=None, keys=path[-1:], types=["bool" if type(default) is bool else "f64"],
                        defaults=[default], config_path=path, startup=True, startup_reader="toml",
                        template_only=template_only)
        chosen = {
            "geiger": setting(["Reactor", "geigerCounterSounds"], True),
            "extra": setting(["Motor Extensions", "advanced"], 1.25),
            "legacy": setting(["releasedUnconsumed"], 1.0, template_only=True),
        }
        generated = port_settings.startup_toml(chosen)
        self.assertEqual(tomllib.loads(generated), {"Reactor": {"geigerCounterSounds": True},
                         "Motor Extensions": {"advanced": 1.25}, "releasedUnconsumed": 1.0})
        with self.assertRaises(ValueError):
            port_settings.startup_toml(chosen | {"duplicate": chosen["geiger"]})
        with self.assertRaises(ValueError):
            port_settings.startup_toml(chosen | {"parent": setting(["Reactor"], False)})
        rust = port_settings.module(chosen, startup_template=True)
        self.assertIn(b'const STARTUP_DEFAULTS_TOML: &str', rust)
        self.assertIn(b'releasedUnconsumed', rust)
        self.assertNotIn(b'const LEGACY:', rust)
        with self.assertRaisesRegex(ValueError, "ambiguous settings identifier"):
            port_settings.module({"startupDefaultsToml": chosen["geiger"]}, startup_template=True)


class SettingsTest(JavaFixture):
    def test_plan_drafts_exact_startup_rules_without_adopting_or_replacing_them(self):
        source = """
import net.neoforged.neoforge.common.ModConfigSpec.*;
class Server {
    final IntValue maxSlots;
    final BooleanValue enabled;
    final DoubleValue gain;
    Server(Builder b) {
        b.push("Machine");
        maxSlots = b.defineInRange("slots", -1, -1, 64);
        enabled = b.define("toggle", false);
        gain = b.defineInRange("gain", 1.25, 0.0, 2.0);
        b.pop();
    }
}"""
        jar, port = self.jar("startup", source), self.root / "prospective"
        owner = "demo/Server"

        def plan(status):
            with redirect_stdout(io.StringIO()) as output:
                self.assertEqual(port_batch.main([jar, "--plan", "--port-dir", str(port), "--json"]), status)
            return json.loads(output.getvalue())["releases"][0]

        row = plan(0)
        self.assertFalse(port.exists())
        self.assertFalse(row["generated"])
        draft = row["settings"]["suggestions"][owner]
        self.assertEqual(draft, {"owner": owner, "startup_scalars": {
            "maxSlots": {"path": ["Machine", "slots"], "rule": ["i32", -1, 64]},
            "enabled": {"path": ["Machine", "toggle"], "rule": ["bool"]},
            "gain": {"path": ["Machine", "gain"], "rule": ["f64", 0.0, 2.0]},
        }})
        with redirect_stdout(io.StringIO()) as output:
            self.assertEqual(port_settings.main([jar, "--draft", owner, "--toml"]), 0)
        startup = json.loads(output.getvalue())
        self.assertEqual(startup["startup_bindings"]["max_slots"], {"type": "i32", "source": "maxSlots"})
        chosen = port_settings.select(port_settings.scan(jar), startup)
        rust = port_settings.module(chosen, startup_bindings=startup["startup_bindings"], startup_template=True)
        self.assertIn(b"max_slots: MAX_SLOTS.or_default(root)", rust)
        self.assertIn(b"slots = -1", rust)
        self.assertIn(b"toggle = false", rust)

        port.mkdir()
        rules = port / "settings-rules.json"
        policy = {"owner": owner, "startup_scalars": {"enabled": {"rule": ["bool"]}}}
        rules.write_text(json.dumps(policy))
        pending = plan(1)
        self.assertEqual(pending["generated"][0]["status"], "missing")
        self.assertEqual(set(pending["settings"]["suggestions"][owner]["startup_scalars"]), {"gain", "maxSlots"})
        self.assertEqual(json.loads(rules.read_text()), policy)
        self.assertFalse((port / port_settings.OUTPUT).exists())
        rules.write_text(json.dumps({"owner": owner, "startup_scalars": {"enabled": {"rule": [None]}}}))
        broken = plan(1)
        self.assertEqual(broken["generated"][0]["status"], "review")
        self.assertFalse(broken["settings"])

    def test_drafts_keep_collisions_and_computed_defaults_for_review(self):
        source = """
import net.neoforged.neoforge.common.ModConfigSpec.*;
class Server {
    final IntValue rowCount, row_count;
    Server(Builder b) {
        rowCount = b.defineInRange("rows", 2, 1, 4);
        row_count = b.defineInRange("columns", 2, 1, 4);
    }
}
class Other {
    final IntValue ticks;
    final BooleanValue active;
    Other(Builder b) {
        ticks = b.defineInRange("ticks", Math.max(1, 5), 1, 10);
        active = b.define("active", true);
    }
}"""
        report = port_settings.scan(self.jar("collision", source))
        drafts = port_settings.drafts(report)
        self.assertEqual(drafts["suggestions"], {
            "demo/Other": {"owner": "demo/Other", "values": {"active": ["bool"]}}
        })
        self.assertIn("ticks", drafts["review"]["demo/Other"])
        self.assertIn("ambiguous", str(drafts["review"]["demo/Server"]))
        with self.assertRaisesRegex(ValueError, "no verified startup paths"):
            port_settings.toml_draft(report, drafts["suggestions"]["demo/Other"])

    def test_direct_aliases_pin_the_key_when_the_whole_startup_path_is_unproved(self):
        source = """
import net.neoforged.neoforge.common.ModConfigSpec.*;
class Server {
    final IntValue count;
    final DoubleValue speed;
    final BooleanValue visible, unknown, repeated, duplicate;
    BooleanValue enabled, changed;
    Server(Builder b) {
        b.push("Tuning");
        count = b.comment("a", "b").defineInRange("machine.item_count", 6, 2, 32);
        speed = b.defineInRange("Movement Speed Multiplier", 1.5, 0.0, 2.5);
        visible = b.define("Show Radius", false);
        enabled = b.define("feature.enabled", true);
        changed = b.define("feature.changed", true);
        unknown = b.define("two  spaces", true);
        repeated = b.define("same key", false);
        duplicate = b.define("same key", true);
    }
    void change() { changed = null; }
}"""
        report = port_settings.scan(self.jar("aliased", source))
        owner = "demo/Server"
        drafts = port_settings.drafts(report)
        policy = drafts["suggestions"][owner]
        self.assertEqual(policy, {"owner": owner, "values": {
            "count": {"key": "machine.item_count", "rule": ["u32", 2, 32]},
            "speed": {"key": "Movement Speed Multiplier", "rule": ["f64", 0.0, 2.5]},
            "visible": {"key": "Show Radius", "rule": ["bool"]},
        }, "initializers": {"enabled": {"key": "feature.enabled", "rule": ["bool"]}}})
        self.assertEqual(set(drafts["review"][owner]), {"<startup>", "changed", "unknown", "repeated", "duplicate"})
        chosen = port_settings.select(report, policy)
        self.assertEqual(chosen["count"]["defaults"], [6])
        self.assertEqual(chosen["visible"]["keys"], ["Show Radius"])
        self.assertIn(b"const SPEED: f64 = 1.5;", port_settings.module(chosen))
        with self.assertRaisesRegex(ValueError, "reclassified"):
            port_settings.check_update(chosen, chosen | {"visible": chosen["visible"] | {"keys": ["Hide Radius"]}})
        with self.assertRaisesRegex(ValueError, "no verified startup paths"):
            port_settings.toml_draft(report, policy)
        for rule in (["bool"], {"key": "visible", "rule": ["bool"]}):
            with self.assertRaisesRegex(ValueError, "exact setting key"):
                port_settings.select(report, {"owner": owner, "values": {"visible": rule}})

    def test_versioned_settings_refuse_drafts_without_shortening_the_shared_visit(self):
        path = self.jar("versioned")
        with zipfile.ZipFile(path, "a") as archive:
            archive.write(self.root / "demo/Server.class", "META-INF/versions/25/demo/Server.class")
            archive.writestr("assets/demo/lang/en_us.json", "{}")
        visited = []
        _, survey = port_settings.survey(path, lambda kind, name, raw: visited.append(name))
        self.assertEqual(visited[-1], "assets/demo/lang/en_us.json")
        self.assertFalse(survey["suggestions"])
        self.assertIn("version-specific", survey["review"]["<release>"])
        with self.assertRaisesRegex(ValueError, "version-specific"):
            port_settings.scan(path)

    def test_marker_free_numeric_settings_owner_shadow_keeps_base_evidence_only(self):
        source = """
import net.neoforged.neoforge.common.ModConfigSpec.*;
class Server {
    final BooleanValue enabled;
    final IntValue ticks;
    Server(Builder b) {
        enabled = b.define("enabled", true);
        ticks = b.defineInRange("ticks", Math.max(1, 5), 1, 10);
    }
}
class Other {
    final BooleanValue active;
    Other(Builder b) { active = b.define("active", false); }
}"""
        path = self.jar("marker-free-shadow", source)
        owner, sibling = "demo/Server", "demo/Other"
        primary = dict(owner=owner, values={"enabled": ["bool"]})
        other = dict(owner=sibling, values={"active": ["bool"]})
        combined = dict(other, additional_values={owner: primary["values"]})
        report = port_settings.scan(path)
        base, drafts = report["owners"], port_settings.drafts(report)
        expected_sibling = port_settings.module(port_settings.select(report, other))
        self.assertTrue(port_settings.select(report, primary)["enabled"]["defaults"][0])
        self.assertTrue(port_settings.select(report, combined)["enabled"]["defaults"][0])
        self.assertIn(owner, drafts["suggestions"])
        self.assertIn("ticks", drafts["review"][owner])

        # These valid class bodies lack the base owner's settings markers,
        # including the whole replacement for Server.
        self.compile_fixture({"demo/Server": "class Server {}",
                              "demo/Unrelated": "class Unrelated {}",
                              "demo/Server$Nested": "class Server$Nested {}"})
        with zipfile.ZipFile(path, "a") as archive:
            for version, name in (("21", "Unrelated"), ("21", "Server$Nested"), ("review", "Server")):
                archive.write(self.root / f"demo/{name}.class", f"META-INF/versions/{version}/demo/{name}.class")
        unrelated = port_settings.scan(path)
        self.assertEqual(unrelated["owners"], base)
        self.assertEqual(port_settings.drafts(unrelated), drafts)

        with zipfile.ZipFile(path, "a") as archive:
            archive.write(self.root / "demo/Server.class", "META-INF/versions/21/demo/Server.class")
        shadowed = port_settings.scan(path)
        self.assertEqual(shadowed["owners"], base | {owner: base[owner] | {"versioned_owner": True}})
        for policy in (primary, combined):
            with self.subTest(policy=policy), self.assertRaisesRegex(ValueError, "demo/Server: review versioned settings owner"):
                port_settings.select(shadowed, policy)
        self.assertEqual(port_settings.module(port_settings.select(shadowed, other)), expected_sibling)
        pending = port_settings.drafts(shadowed)
        self.assertNotIn(owner, pending["suggestions"])
        self.assertEqual(pending["suggestions"][sibling], drafts["suggestions"][sibling])
        self.assertEqual(pending["review"][owner], drafts["review"][owner] | {
            "<owner>": "demo/Server: review versioned settings owner"})
        _, surveyed = port_settings.survey(path, None)
        self.assertEqual(surveyed, pending)

    def test_static_builder_helpers_keep_server_and_client_sinks_separate(self):
        source = """
import net.neoforged.neoforge.common.ModConfigSpec;
import net.neoforged.neoforge.common.ModConfigSpec.*;
class Server {
    static final ModConfigSpec SERVER, CLIENT;
    static {
        Builder srv = new Builder();
        Builder cli = new Builder();
        setup(srv);
        visuals(cli);
        SERVER = srv.build();
        CLIENT = cli.build();
    }
    private static void setup(Builder b) {
        b.push("Worker");
        Presets.interval = b.defineInRange("commandDelay", 30, 0, 1000);
        Presets.scale = b.define("scale", Double.valueOf(1.25));
        b.pop();
    }
    private static void visuals(Builder b) {
        Visuals.enabled = b.define("commandDelay", false);
    }
    static class Presets { static IntValue interval; static ConfigValue<Double> scale; }
    static class Visuals { static BooleanValue enabled; }
}
"""
        owner = "demo/Server$Presets"
        report = port_settings.scan(self.jar("static_builder_helpers", source))
        self.assertIn(owner, report["owners"])
        policy = {"owner": owner, "startup_scalars": {"interval": {
            "path": ["Worker", "commandDelay"], "rule": ["u16", 0, 1000]}}}
        chosen = port_settings.select(report, policy)["interval"]
        self.assertEqual(chosen["defaults"], [30])
        self.assertEqual(chosen["config_path"], ["Worker", "commandDelay"])
        self.assertEqual(chosen["spec"], "SERVER")

        scale = {"owner": owner, "startup_scalars": {"scale": {
            "path": ["Worker", "scale"], "rule": ["f64"]}}}
        chosen = port_settings.select(report, scale)["scale"]
        self.assertEqual(chosen["defaults"], [1.25])
        self.assertNotIn("bounds", chosen)
        draft = port_settings.drafts(report)["suggestions"][owner]
        self.assertEqual(draft["startup_scalars"]["scale"], scale["startup_scalars"]["scale"])
        mixed = source.replace("Visuals.enabled", "Presets.enabled").replace(
            "static IntValue interval;", "static IntValue interval; static BooleanValue enabled;")
        mixed_report = port_settings.scan(self.jar("mixed", mixed))
        with self.assertRaisesRegex(ValueError, "separate startup specs"):
            port_settings.toml_draft(mixed_report, port_settings.drafts(mixed_report)["suggestions"][owner])
        scale["startup_scalars"]["scale"]["rule"] = ["f64", 0.0, 2.0]
        with self.assertRaises(ValueError):
            port_settings.select(report, scale)

        for name, changed in (
            ("two_owners_one_builder", source.replace("setup(srv);", "setup(cli);")),
            ("unbuilt_builder", source.replace("SERVER = srv.build();", "SERVER = null;")),
            ("shadowed_section", source.replace("b.pop();",
                'b.pop(); Presets.shadow = b.define("Worker", true);').replace(
                "static IntValue interval;", "static IntValue interval; static BooleanValue shadow;")),
        ):
            with self.subTest(name=name), self.assertRaises(ValueError):
                port_settings.select(port_settings.scan(self.jar(name, changed)), policy)

    def test_catnip_bool_requires_literal_key_direct_receiver_and_single_write(self):
        base = """
public class ConfigBase {
    public static class ConfigBool {}
    public ConfigBool b(boolean enabled, String key, String... notes) { return new ConfigBool(); }
}"""
        source = """
import net.createmod.catnip.config.ConfigBase;
class Recipe extends ConfigBase {
    final ConfigBool fieldAlias = b(true, "gameVisibleKey", "comment");
    final ConfigBool muted = b(false, "muted");
    final ConfigBool computed = b(Boolean.getBoolean("mode"), "computed", "comment");
    ConfigBool reassigned = b(true, "reassigned");
    void replace() { reassigned = null; }
}"""
        owner = "demo/Recipe"
        other_owner = "demo/Network"
        network = """
import net.createmod.catnip.config.ConfigBase;
class Network extends ConfigBase {
    final ConfigBool stopNetworks = b(false, "disableStress", "comment");
}"""
        override = """
import net.createmod.catnip.config.ConfigBase;
class Redirected extends ConfigBase {
    final ConfigBool option = b(false, "option");
    public ConfigBool b(boolean enabled, String key, String... notes) { return super.b(!enabled, key, notes); }
}"""
        self.compile_fixture({port_settings.CATNIP: base, owner: source, other_owner: network,
                              "demo/Redirected": override})
        archive = self.root / "recipe.jar"
        with zipfile.ZipFile(archive, "w") as jar:
            jar.writestr("fabric.mod.json", '{"id":"demo"}')
            for compiled in (owner, other_owner, "demo/Redirected"):
                jar.write(self.root / (compiled + ".class"), compiled + ".class")
        report = port_settings.scan(archive)
        self.assertNotIn("demo/Redirected", report["owners"])
        recipe = {"owner": owner, "catnip_bools": {"fieldAlias": "gameVisibleKey"}}
        network = {"owner": other_owner, "catnip_bools": {"stopNetworks": "disableStress"}}
        self.assertEqual(port_settings.drafts(report, recipe)["suggestions"], {
            owner: {"owner": owner, "catnip_bools": {"muted": "muted"}}, other_owner: network
        })
        self.assertEqual(set(port_settings.select(report, {"sections": [recipe, network]})),
                         {"gameVisibleKey", "disableStress"})
        with self.assertRaisesRegex(ValueError, "missing or unsupported scalar"):
            port_settings.select(report, {"owner": owner, "values": {"fieldAlias": ["bool"]}})
        for bad in ([recipe, recipe], [recipe, {"sections": [network]}],
                    [recipe, {"owner": other_owner, "catnip_bools": {"stopNetworks": "gameVisibleKey"}}]):
            with self.assertRaises(ValueError):
                port_settings.select(report, {"sections": bad})
        pick = lambda fields: port_settings.select(report, {"owner": owner, "catnip_bools": fields})
        selected = pick({"fieldAlias": "gameVisibleKey", "muted": "muted"})
        self.assertIn(b"const GAME_VISIBLE_KEY: bool = true;", port_settings.module(selected))
        self.assertIn(b"const MUTED: bool = false;", port_settings.module(selected))
        for fields in ({"fieldAlias": "fieldAlias"}, {"computed": "computed"},
                       {"reassigned": "reassigned"}):
            with self.assertRaisesRegex(ValueError, "missing or ambiguous exact Catnip"):
                pick(fields)

    def jar(self, name, source=SERVER):
        self.compile_fixture({port_settings.SPECS[0]: SPEC, "demo/Server": source})
        archive = self.root / (name + ".jar")
        with zipfile.ZipFile(archive, "w") as jar:
            jar.writestr("fabric.mod.json", '{"id":"demo"}')
            jar.writestr("assets/demo/blockstates/oak_crate.json", "{}")
            for path in (self.root / "demo").glob("*.class"):
                jar.write(path, path.relative_to(self.root))
        return str(archive)

    def test_direct_doubles_bind_erased_and_static_sinks_but_refuse_writers(self):
        source = """
import net.neoforged.neoforge.common.ModConfigSpec;
import net.neoforged.neoforge.common.ModConfigSpec.*;
class Server {
    final ConfigValue<Double> chance;
    DoubleValue altered;
    private static final Builder BUILDER = new Builder();
    static ModConfigSpec SPEC;
    static DoubleValue RATE;
    static {
        BUILDER.comment("header").comment("detail");
        BUILDER.comment("metadata").push("machine");
        RATE = BUILDER.defineInRange("conversion_rate", 0.75, 0.01, 1.0);
        BUILDER.pop();
        SPEC = BUILDER.build();
    }
    Server(Builder b) {
        chance = b.comment("one", "two").defineInRange("spawn_chance", 0.2, 0.0, 1.0);
        altered = b.defineInRange("altered", 0.25, 0.0, 1.0);
    }
    void change() { altered = null; }
}
"""
        report = port_settings.scan(self.jar("direct_double", source))
        owner = "demo/Server"
        rule = {"key": "spawn_chance", "rule": ["f64", 0.0, 1.0]}
        policy = {"owner": owner, "values": {"chance": rule},
                  "ranged_static_specs": {"RATE": {"path": ["machine", "conversion_rate"],
                                           "rule": ["f64", 0.01, 1.0]}}}
        chosen = port_settings.select(report, policy)
        self.assertEqual(chosen["chance"]["defaults"], [0.2])
        self.assertIn(b"const RATE_MIN: f64 = 0.01;", port_settings.module(chosen))
        self.assertIn("additional or ambiguous settings writer", report["owners"][owner]["review"]["altered"]["reason"])
        for bad in ({"key": "chance", "rule": rule["rule"]}, {"key": rule["key"], "rule": ["f64", 0, 1]}):
            with self.assertRaises(ValueError):
                port_settings.select(report, {"owner": owner, "values": {"chance": bad}})

    def test_literal_leaf_keys_and_double_ranges_are_review_only(self):
        source = """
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
    final BooleanValue otherEnabled;
    Other(Builder b) { otherEnabled = b.define("Enable harvesting", true); }
}"""
        scan = port_settings.scan(self.jar("aliases", source))
        owner = scan["owners"]["demo/Server"]
        builder = port_settings.SPECS[0] + "$Builder"
        self.assertEqual(owner["descriptor"], f"(L{builder};)V")
        self.assertEqual(set(owner["values"]), {"scale"})
        self.assertFalse(owner["initializers"])
        values = {field: row["literal"] for field, row in owner["review"].items()}
        self.assertEqual(values["ratio"], dict(
            key="Loss per step", operand=0.625, bounds=[-0.5, 2.25],
            factory=[builder, "defineInRange", f"(Ljava/lang/String;DDD)L{port_settings.SPECS[0]}$DoubleValue;"]))
        self.assertEqual(owner["values"]["scale"]["key"], "scale")
        with self.assertRaisesRegex(ValueError, "review exact setting key"):
            port_settings.select(scan, {"owner": "demo/Server", "values": {"scale": ["u8", 0, 2]}})
        self.assertEqual(values["enabled"]["key"], "Enable harvesting")
        self.assertIs(values["enabled"]["operand"], False)
        self.assertIs(scan["owners"]["demo/Other"]["review"]["otherEnabled"]["literal"]["operand"], True)
        self.assertEqual(values["rows"]["key"], "Row count")
        self.assertEqual(values["rows"]["bounds"], [1, 16])
        for name, rule in {"enabled": ["bool"], "rows": ["u8", 1, 16]}.items():
            for selector_kind in ("values", "initializers"):
                with self.subTest(name=name, selector_kind=selector_kind), self.assertRaisesRegex(ValueError, "expected key"):
                    port_settings.select(scan, {"owner": "demo/Server", selector_kind: {name: rule}})

        collision = port_settings.scan(self.jar("aliases-collision", source.replace("otherEnabled", "enabled")))
        for name in ("demo/Server", "demo/Other"):
            with self.subTest(owner=name):
                self.assertNotIn("literal", collision["owners"][name]["review"]["enabled"])

    def test_reviewed_display_leaf_requires_exact_owner_factory_and_boolean_default(self):
        source = SERVER.replace('define("enabled", true)', 'define("Enable unrelated feature", true)')
        scan = port_settings.scan(self.jar("display-key", source))
        spec = port_settings.SPECS[0]
        rule = dict(key="Enable unrelated feature", expected=True,
                    factory=[f"{spec}$Builder", "define", f"(Ljava/lang/String;Z)L{spec}$BooleanValue;"])
        policy = dict(owner="demo/Server", reviewed_leaves={"enabled": rule})
        selected = port_settings.select(scan, policy)
        self.assertEqual(selected["enabled"]["defaults"], [True])
        self.assertEqual(selected["enabled"]["label"], rule["key"])
        self.assertIn(b"const ENABLED: bool = true;", port_settings.module(selected))
        for edit in (dict(expected=False), dict(expected=1), dict(key="Enable other feature"),
                     dict(factory=[f"{spec}$Builder", "define", "(Ljava/lang/String;I)V"])):
            with self.subTest(edit=edit), self.assertRaises(ValueError):
                port_settings.select(scan, dict(policy, reviewed_leaves={"enabled": rule | edit}))
        for owner in ("demo/Other", "demo/Server$Box"):
            with self.assertRaises(ValueError):
                port_settings.select(scan, dict(policy, owner=owner))
        with self.assertRaisesRegex(ValueError, "missing or changed"):
            port_settings.select(port_settings.scan(self.jar("field-key", SERVER)), policy)
        duplicate = source.replace('final BooleanValue enabled;', 'final BooleanValue enabled, alias;')
        duplicate = duplicate.replace('        crate =', '        alias = b.define("Enable unrelated feature", false);\n        crate =')
        with self.assertRaisesRegex(ValueError, "missing or changed"):
            port_settings.select(port_settings.scan(self.jar("shared-display-key", duplicate)), policy)
        # Existing field-key strict path and resulting source remain unchanged.
        radius = dict(owner="demo/Server", values={"radius": ["u8", 1, 10]})
        self.assertEqual(port_settings.module(port_settings.select(scan, radius)),
                         port_settings.module(port_settings.select(scan, radius | {"reviewed_leaves": {}})))

    def test_reviewed_key_collisions_do_not_change_legacy_selection(self):
        source = """
import net.neoforged.neoforge.common.ModConfigSpec.*;
class Server {
    final BooleanValue strictFlag, strictAlias, mutableAlias, displayOne, displayTwo, free;
    BooleanValue mutableFlag;
    Server(Builder b) {
        strictFlag = b.define("strictFlag", true);
        mutableFlag = b.define("mutableFlag", true);
        strictAlias = b.define("strictFlag", false);
        mutableAlias = b.define("mutableFlag", false);
        displayOne = b.define("Same display key", false);
        displayTwo = b.define("Same display key", false);
        free = b.define("Unique display key", false);
    }
}"""
        legacy = dict(owner="demo/Server", values={"strictFlag": ["bool"]},
                      initializers={"mutableFlag": ["bool"]})
        report = port_settings.scan(self.jar("reviewed-key-collisions", source))
        row = report["owners"][legacy["owner"]]
        expected = port_settings.scan(self.jar("reviewed-key-control", source.replace(
            'strictAlias = b.define("strictFlag", false);', 'strictAlias = b.define("Free strict alias", false);'
        ).replace(
            'mutableAlias = b.define("mutableFlag", false);', 'mutableAlias = b.define("Free mutable alias", false);'
        )))
        for key in ("values", "initializers"):
            self.assertEqual(row[key], expected["owners"][legacy["owner"]][key])
        self.assertEqual(port_settings.module(port_settings.select(report, legacy)),
                         port_settings.module(port_settings.select(expected, legacy)))
        spec = port_settings.SPECS[0]
        rule = dict(expected=False, factory=[
            f"{spec}$Builder", "define", f"(Ljava/lang/String;Z)L{spec}$BooleanValue;"
        ])
        for field, key in (("strictAlias", "strictFlag"), ("mutableAlias", "mutableFlag"),
                           ("displayOne", "Same display key"), ("displayTwo", "Same display key")):
            with self.subTest(field=field):
                self.assertNotIn("literal", row["review"][field])
                self.assertIn("ambiguous settings key", row["review"][field]["reviewed_blocker"])
                with self.assertRaisesRegex(ValueError, "missing or changed"):
                    port_settings.select(report, legacy | {"reviewed_leaves": {field: rule | {"key": key}}})
        selected = port_settings.select(report, legacy | {
            "reviewed_leaves": {"free": rule | {"key": "Unique display key"}}
        })
        self.assertEqual(selected["free"]["defaults"], [False])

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
        self.assertEqual(row["values"], {"known": dict(key="known", operand=True, bounds=[])})
        self.assertFalse(row["initializers"])
        self.assertEqual(len(row["review"]), 9)
        for entry in row["review"].values():
            self.assertNotIn("literal", entry)
        self.assertIn("expected key", row["review"]["alias"]["reason"])
        self.assertIn("ambiguous settings key", row["review"]["alias"]["reviewed_blocker"])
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
        # The generated native JSON object only projects the exact already selected tuple.
        group = dict(name="Magnet", mode="serde", copy=True, deny_unknown=False, fields=[
            dict(key="magnetRange", source="basic", parameter="range"),
            dict(key="advancedMagnetRange", source="advanced", parameter="range"),
            dict(key="filterSlots", source="basic", parameter="slots"),
            dict(key="slotsInRow", source="basic", parameter="width"),
        ])
        extended = dict(rules, json_groups=[group])
        self.assertEqual(port_settings.select(scan, extended), selected)
        projected = port_settings.module_for_policy(selected, extended)
        self.assertTrue(projected.startswith(native))
        self.assertEqual(port_settings.render_locked_json_groups(native, rules, extended), projected)
        self.assertIn(b"magnet_range: BASIC.2,", projected)
        self.assertIn(b"advanced_magnet_range: ADVANCED.2,", projected)
        self.assertIn(b"filter_slots: BASIC.0,", projected)
        self.assertIn(b"slots_in_row: BASIC.1,", projected)
        self.assertIn(b"(1..=20).contains(&self.magnet_range)", projected)
        self.assertIn(b"(1..=6).contains(&self.slots_in_row)", projected)

        for field in (
            dict(key="magnetRange", source="basic", parameter="missing"),
            dict(key="magnetRange", source="row", parameter="slots"),
            dict(key="magnetRange", source="basic"),
            dict(key="magnetRange", source="basic", parameter="slots", **{"as": "i64"}),
            dict(key="magnetRange", source="basic", parameter="slots", field="alias"),
        ):
            with self.subTest(field=field), self.assertRaises(ValueError):
                port_settings.select(scan, dict(rules, json_groups=[dict(group, fields=[field])]))
        for bad_output in (
            native.replace(b"const BASIC: (usize, usize, u8) = (9, 3, 3);",
                           b"const BASIC: (usize, u8, usize) = (9, 3, 3);"),
            native.replace(b"const BASIC: (usize, usize, u8) = (9, 3, 3);",
                           b"const BASIC: (usize, usize, u8) = (9, 3, 21);"),
            native.replace(b"const BASIC: (usize, usize, u8) = (9, 3, 3);",
                           b"const BASIC: (usize, usize, u8) = (9, 3, 1 + 2);"),
            native + b"pub(crate) const BASIC: (usize, usize, u8) = (9, 3, 3);\n",
        ):
            with self.subTest(output=bad_output), self.assertRaises(ValueError):
                port_settings.render_locked_json_groups(bad_output, rules, extended)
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

    def test_wide_settings_bind_local_range_definitions_and_factory_arguments(self):
        source = """
import net.neoforged.neoforge.common.ModConfigSpec.*;
class Server {
    final Limits low, high, altered;
    Server(Builder b) {
        low = new Limits(b, "Small", "low", 1, 2, 3, 4, 5, 6);
        high = make(b, "Large", "high", 2, 4, 6, 8, 10, 12);
        altered = swap(b, "Other", "altered", 1, 2, 3, 4, 5, 6);
    }
    static Limits make(Builder b, String name, String key, int a, int c, int d, int e, int f, int g) {
        return new Limits(b, name, key, a, c, d, e, f, g);
    }
    static Limits swap(Builder b, String name, String key, int a, int c, int d, int e, int f, int g) {
        return new Limits(b, name, key, a, c, d, e, g, f);
    }
}
class Limits {
    final IntValue one, two, three, four, five, six;
    Limits(Builder b, String label, String key, int a, int c, int d, int e, int f, int g) {
        one = b.defineInRange("one", a, 1, 16);
        two = b.defineInRange("two", c, 1, 16);
        three = b.defineInRange("three", d, 1, 16);
        four = b.defineInRange("four", e, 1, 16);
        five = b.defineInRange("five", f, 1, 16);
        six = b.comment("tail").defineInRange("six", g, 1, 16);
    }
}
"""
        params = [[k, "u8", 1, 16] for k in ("one", "two", "three", "four", "five", "six")]
        schema = dict(fields=["low", "high"], parameters=params)

        def read(report, **changes):
            rules = dict(owner="demo/Server", forwarded={"demo/Limits": schema | changes})
            return port_settings.select(report, rules)

        report = port_settings.scan(self.jar("wide", source))
        selected = read(report)
        self.assertEqual(selected["low"]["defaults"], [1, 2, 3, 4, 5, 6])
        self.assertEqual(selected["high"]["parameters"][-1]["operand"], 9)
        self.assertEqual(selected["high"]["factory"][1], "make")
        self.assertIn(b"= (2, 4, 6, 8, 10, 12);", port_settings.module(selected))
        for change in (dict(fields=["altered"]), dict(parameters=params[:-1]),
                       dict(parameters=params[:-1] + [["six", "u8", 1, 15]]),
                       dict(parameters=params[:-1] + [["renamed", "u8", 1, 16]])):
            with self.subTest(change=change), self.assertRaises(ValueError):
                read(report, **change)
        for arg in ("g+1", "f"):
            changed = source.replace('"six", g,', f'"six", {arg},')
            with self.subTest(arg=arg), self.assertRaises(ValueError):
                read(port_settings.scan(self.jar("computed", changed)))

    def test_parent_owned_sections_bind_literal_defaults_without_running_release_code(self):
        source = """
interface Provider { Entry define(String key, Object n); }
class Entry {}
class Base { Base finish() { throw new AssertionError(); } }
class Panel extends Base {
    Entry scale;
    Panel(Server parent, String name, int n, String... notes) {
        scale = parent.api.define("scaleFactor", n);
    }
    Panel finish() { super.finish(); return this; }
    Panel replace() { return null; }
}
class Adjusted {
    Entry hidden;
    Adjusted(Server parent, String name, int n, String... notes) {
        hidden = parent.api.define("newValue", n + 1);
    }
}
class Server {
    final Provider api;
    Panel small, large, altered, computed, replaced, annotated;
    Adjusted adjusted;
    Server(Provider p) {
        api = p;
        small = new Panel(this, "Small", 2);
        large = new Panel(this, "Large", 12).finish();
        altered = new Panel(this, "Altered", 10);
        computed = new Panel(this, "Computed", Math.max(3, 8));
        replaced = new Panel(this, "Replaced", 6).replace();
        annotated = new Panel(this, "Annotated", 5, "extra");
        adjusted = new Adjusted(this, "Adjusted", 2);
    }
}
class Writer { static void edit(Server target) { target.altered = null; } }
class Theme {
    final Provider api;
    Palette palette;
    Theme(Provider p) { api = p; palette = new Palette(this, "Tones", 4).activate(); }
}
class Palette {
    final Entry shades;
    Palette(Theme parent, String name, int n, String... notes) {
        shades = parent.api.define("shades", n);
    }
    Palette activate() { return this; }
}
"""
        report = port_settings.scan(self.jar("sections", source))
        panel = dict(fields=["small", "large"], parameters=[["scaleFactor", "u8", 1, 32]])
        palette = dict(fields=["palette"], parameters=[["shades", "u8", 1, 32]])
        rules = dict(owner="demo/Server", forwarded={"demo/Panel": panel},
                     additional_forwarded={"demo/Theme": {"demo/Palette": palette}})
        selected = port_settings.select(report, rules)
        self.assertEqual(set(selected), {"small", "large", "palette"})
        self.assertEqual(selected["large"]["defaults"], [12])
        self.assertEqual(selected["large"]["factory"][1], "finish")
        param = selected["large"]["parameters"][0]
        self.assertEqual((param["key"], param["field"], param["bounds"]), ("scaleFactor", "scale", None))
        self.assertEqual(param["provider"][0], "demo/Provider")
        self.assertIn(b"const PALETTE: u8 = 4;", port_settings.module(selected))
        review = report["owners"]["demo/Server"]["review"]
        self.assertIn("writer", review["altered"]["reason"])
        for name in ("altered", "computed", "replaced", "annotated", "adjusted"):
            with self.subTest(field=name), self.assertRaises(ValueError):
                group = "demo/Adjusted" if name == "adjusted" else "demo/Panel"
                self.assertIn(name, review)
                port_settings.select(report, dict(rules, forwarded={group: dict(panel, fields=[name])}))
        for change in (dict(additional_forwarded={"demo/Server": {}}),
                       dict(additional_forwarded={"demo/Unknown": {"demo/Palette": palette}}),
                       dict(forwarded={"demo/Panel": dict(panel, parameters=[["scale", "u8", 1, 32]])}),
                       dict(forwarded={"demo/Panel": dict(panel, parameters=[["scaleFactor", "u8", 1, 8]])})):
            with self.subTest(change=change), self.assertRaises(ValueError):
                port_settings.select(report, rules | change)
        for change in (dict(parameters=[param | {"field": "renamed"}]), dict(defaults=[11]),
                       dict(label="Other"), dict(factory=None)):
            with self.assertRaises(ValueError):
                port_settings.check_update(selected, selected | {"large": selected["large"] | change})

    def test_parent_section_and_direct_defaults_can_share_a_builder(self):
        source = """
import net.neoforged.neoforge.common.ModConfigSpec.*;
class Server {
    final IntValue width;
    final Group items;
    Server(Builder builder) {
        width = builder.defineInRange("width", 9, 1, 12);
        items = new Group(this, "Items", 36);
    }
    Entry define(String key, Object value) { throw new AssertionError(); }
}
class Entry {}
class Group {
    final Entry slots;
    Group(Server parent, String label, int n, String... notes) { slots = parent.define("slots", n); }
}
"""
        report = port_settings.scan(self.jar("combined", source))
        rules = dict(owner="demo/Server", values={"width": ["u8", 1, 12]},
                     forwarded={"demo/Group": dict(fields=["items"], parameters=[["slots", "u8", 1, 128]])})
        chosen = port_settings.select(report, rules)
        self.assertEqual({k: v["defaults"] for k, v in chosen.items()}, {"width": [9], "items": [36]})
        with self.assertRaises(ValueError):
            port_settings.select(report, rules | {"values": {"items": ["u8", 1, 12]}})

    def test_section_entry_cannot_be_reassigned_from_an_unrelated_helper(self):
        source = """
class Server {
    Config config;
    Server() { config = new Config(this, "Configuration", 8); }
    Entry define(String key, Object n) { throw new AssertionError(); }
}
class Entry {}
class Config {
    Entry depth;
    Config(Server parent, String label, int n, String... notes) { depth = parent.define("depth", n); }
}
class Helper { static void change(Config c) { c.depth = null; } }
"""
        report = port_settings.scan(self.jar("writer", source))
        self.assertIn("writer", report["owners"]["demo/Server"]["review"]["config"]["reason"])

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

    def test_named_json_groups_extend_existing_legacy_settings_without_new_source_rows(self):
        import subprocess
        from unittest.mock import patch

        archive = self.jar("json_groups")
        prior = {"owner": "demo/Server", "values": RULES["values"]}
        menu = {"name": "Menu", "fields": ["radius"], "copy": False, "deny_unknown": True}
        behavior = {"name": "Behavior", "fields": ["enabled"], "copy": True, "deny_unknown": False}
        first = dict(prior, json_groups=[menu])
        extended = dict(prior, json_groups=[menu, behavior])
        evidence = port_settings.scan(archive)
        original = port_settings.select(evidence, prior)
        selected = port_settings.select(evidence, extended)
        self.assertEqual(selected, original)
        old = port_settings.module_for_policy(original, prior)
        expected = port_settings.module_for_policy(selected, extended)
        self.assertTrue(expected.startswith(old))
        self.assertEqual(port_settings.render_locked_json_groups(old, prior, extended), expected)
        first_output = port_settings.module_for_policy(port_settings.select(evidence, first), first)
        self.assertEqual(port_settings.render_locked_json_groups(first_output, first, extended), expected)
        for bad_output in (
            old.replace(b"const RADIUS: u8 = 3;", b"const RADIUS: u8 = 1 + 2;"),
            old.replace(b"const RADIUS: u8 = 3;", b"const RADIUS: u16 = 3;"),
            old.replace(b"const RADIUS: u8 = 3;", b"const RADIUS: u8 = 11;"),
            old.replace(b"const RADIUS: u8 = 3;", b"const MISSING: u8 = 3;"),
            old + b"pub(crate) const RADIUS: u8 = 3;\n",
        ):
            with self.subTest(literal=bad_output), self.assertRaises(ValueError):
                port_settings.render_locked_json_groups(bad_output, prior, extended)
        self.assertIn(b'#[serde(default, rename_all = "camelCase", deny_unknown_fields)]', expected)
        self.assertIn(b"pub(crate) struct JsonMenu", expected)
        self.assertIn(b"pub(crate) radius: u8,", expected)
        self.assertIn(b"radius: RADIUS,", expected)
        self.assertIn(b"(1..=10).contains(&self.radius)", expected)
        self.assertIn(b"#[derive(Clone, Copy, serde::Deserialize)]", expected)
        self.assertIn(b"pub(crate) struct JsonBehavior", expected)
        self.assertIn(b"enabled: ENABLED,", expected)
        self.assertEqual(expected.count(b"pub(crate) fn valid("), 1)
        # Value-backed native readers deliberately retain their different admission rules.
        direct = dict(name="Object", mode="value_strict", copy=True, deny_unknown=False, fields=[
            dict(key="radius", source="radius"), dict(key="enabled", source="enabled", field="active")
        ])
        lenient = dict(name="Lenient", mode="value_lenient", copy=True, deny_unknown=False, fields=[
            dict(key="radius", source="radius", **{"as": "i64"}), dict(key="enabled", source="enabled")
        ])
        for group in (direct, lenient):
            extended_reader = dict(prior, json_groups=[group])
            selected_reader = port_settings.select(evidence, extended_reader)
            self.assertEqual(selected_reader, original)
            rendered = port_settings.module_for_policy(selected_reader, extended_reader)
            self.assertTrue(rendered.startswith(old))
            self.assertEqual(port_settings.render_locked_json_groups(old, prior, extended_reader), rendered)
        strict = port_settings.module_for_policy(original, dict(prior, json_groups=[direct]))
        self.assertIn(b"pub(crate) active: bool,", strict)
        self.assertIn(b'value.as_bool()?', strict)
        self.assertIn(b'u8::try_from(value.as_u64()?).ok()?', strict)
        self.assertIn(b'parsed.valid().then_some(parsed)', strict)
        permissive = port_settings.module_for_policy(original, dict(prior, json_groups=[lenient]))
        self.assertIn(b"pub(crate) radius: i64,", permissive)
        self.assertIn(b"radius: i64::from(RADIUS),", permissive)
        self.assertIn(b"serde_json::Value::as_i64", permissive)
        self.assertNotIn(b"fn valid(", permissive)
        for invalid in (
            dict(direct, deny_unknown=True),
            dict(direct, fields=[dict(key="radius", source="radius", field="crate")]),
            dict(direct, fields=[dict(key="radius", source="radius"), dict(key="other", source="radius")]),
            dict(lenient, fields=[dict(key="radius", source="radius")]),
            dict(lenient, fields=[dict(key="enabled", source="enabled", **{"as": "i64"})]),
        ):
            with self.subTest(invalid=invalid), self.assertRaises(ValueError):
                port_settings.select(evidence, dict(prior, json_groups=[invalid]))
        self.assertEqual(port_modules.check_settings_extension_policies(prior, first), set())
        self.assertEqual(port_modules.check_settings_extension_policies(first, extended), set())
        for bad in (
            [],
            [dict(menu, name="menu")],
            [dict(menu, copy=1)],
            [dict(menu, fields=["radius", "radius"])],
            [dict(menu, fields=["crate"])],
            [dict(menu, fields=["missing"])],
            [menu, dict(behavior, name="Menu")],
            [menu, dict(behavior, fields=["radius"])],
        ):
            with self.subTest(bad=bad), self.assertRaises(ValueError):
                port_settings.select(evidence, dict(prior, json_groups=bad))
        for before, after in (
            (first, first),
            (first, prior),
            (first, dict(prior, json_groups=[behavior, menu])),
            (first, dict(prior, json_groups=[dict(menu, copy=True), behavior])),
            (prior, dict(extended, values={"radius": ["u8", 0, 10], "enabled": ["bool"]})),
            (prior, dict(extended, provider={"unknown": "other"})),
        ):
            with self.subTest(after=after), self.assertRaises(ValueError):
                port_modules.check_settings_extension_policies(before, after)

        root = (self.root / "tracked_json").resolve()
        root.mkdir()

        def git(*args):
            return subprocess.check_output(["git", "-C", str(root), *args], text=True).strip()

        git("init", "-q")
        port = root / "mods" / "demo"
        (port / "src").mkdir(parents=True)
        (port / "Cargo.toml").write_text('[package]\nname="demo"\n', encoding="utf-8")
        policy = port / "settings-rules.json"
        policy.write_text(json.dumps(prior), encoding="utf-8")
        output = port / port_settings.OUTPUT
        output.write_bytes(old)
        entry = {"port": str(port), "jar": archive}
        with patch.object(port_modules, "ROOT", root):
            port_modules.refresh([entry], ["settings"], write=True, explicit=True)
            lock = port / port_modules.LOCK
            locked = lock.read_bytes()
            git("add", "mods")
            git("-c", "user.name=Test", "-c", "user.email=test@example.invalid", "commit", "-qm", "prior")
            revision = git("rev-parse", "HEAD")
            policy.write_bytes(policy.read_bytes() + b"\n")
            git("add", "mods")
            git("-c", "user.name=Test", "-c", "user.email=test@example.invalid", "commit", "-qm", "wrong")
            wrong = git("rev-parse", "HEAD")
            policy.write_text(json.dumps(extended), encoding="utf-8")
            with self.assertRaisesRegex(ValueError, "exact locked rules"):
                port_modules.refresh([entry], extend_settings=wrong, write=True)
            output.write_bytes(old + b"// local edit\n")
            with self.assertRaisesRegex(ValueError, "exact previous settings output"):
                port_modules.refresh([entry], extend_settings=revision, write=True)
            output.write_bytes(old)
            preview = port_modules.refresh([entry], extend_settings=revision)
            self.assertTrue(preview[0]["changes"])
            self.assertEqual(output.read_bytes(), old)
            self.assertEqual(lock.read_bytes(), locked)
            port_modules.refresh([entry], extend_settings=revision, write=True)
            self.assertEqual(output.read_bytes(), expected)
            actual, previous = json.loads(lock.read_bytes()), json.loads(locked)
            del actual["modules"]["settings"]
            del previous["modules"]["settings"]
            self.assertEqual(actual, previous)
            self.assertFalse(port_modules.refresh([entry])[0]["changes"])

    def test_render_locked_json_settings_retains_exact_protected_receipts_and_sibling_projection(self):
        import hashlib
        import os
        import subprocess
        from contextlib import redirect_stderr
        from unittest.mock import patch

        archive = self.jar("locked_json")
        before = {"owner": "demo/Server", "values": RULES["values"]}
        group = {"name": "Menu", "fields": ["radius", "enabled"], "copy": False, "deny_unknown": True}
        after = dict(before, json_groups=[group])
        evidence = port_settings.scan(archive)
        old_output = port_settings.module_for_policy(port_settings.select(evidence, before), before)
        expected = port_settings.module_for_policy(port_settings.select(evidence, after), after)
        root = (self.root / "render_only").resolve()
        root.mkdir()

        def git(*args):
            return subprocess.check_output(["git", "-C", str(root), *args], text=True).strip()

        def sha(raw):
            return hashlib.sha256(raw).hexdigest()

        git("init", "-q")
        ports, originals = [], []
        with patch.object(port_modules, "ROOT", root):
            for name in ("first", "second", "third"):
                port = root / "mods" / name
                (port / "src").mkdir(parents=True)
                (port / "Cargo.toml").write_text(f'[package]\nname="{name}"\n', encoding="utf-8")
                rule = port / "settings-rules.json"
                rule.write_text(json.dumps(before), encoding="utf-8")
                output = port / port_settings.OUTPUT
                output.write_bytes(old_output)
                if name == "first":
                    port_modules.refresh([{"port": str(port), "jar": archive}],
                                         ["settings"], write=True, explicit=True)
                    original_lock = json.loads((port / port_modules.LOCK).read_bytes())
                receipt = dict(original_lock, package=name, modules=dict(original_lock["modules"]))
                if name == "second":
                    # A separate known prior retained resource with a projection, not a whole-file digest.
                    parts = dict(namespace="demo", owner="demo/Parts", groups={
                        "hat": {"mode": "attachments", "fields": {"hat": "HAT"}}})
                    (port / "parts-rules.json").write_text(json.dumps(parts), encoding="utf-8")
                    part_output = port / port_modules.output_path(port, "parts")
                    part_output.write_bytes(b"// retained native output\n")
                    relative = "resources/assets/demo/moddedmc/display_parts.json"
                    asset = port / relative
                    asset.parent.mkdir(parents=True)
                    asset.write_bytes(b'{"hat":"demo:hat","unowned":"demo:extra"}\n')
                    receipt["modules"]["parts"] = port_modules.describe(
                        port, "parts", part_output.read_bytes(), {relative: asset.read_bytes()}, {relative: {"hat"}}
                    )
                    self.assertNotEqual(receipt["modules"]["parts"]["resources"][relative], sha(asset.read_bytes()))
                lock = port / port_modules.LOCK
                locked = (json.dumps(receipt, sort_keys=True, indent=2) + "\n").encode()
                lock.write_bytes(locked)
                ports.append({"port": str(port)})
                originals.append((rule, output, lock, locked))
            git("add", "mods")
            git("-c", "user.name=Test", "-c", "user.email=test@example.invalid", "commit", "-qm", "protected prior")
            revision = git("rev-parse", "HEAD")
            git("update-ref", "refs/remotes/origin/main", revision)

            first_rule = originals[0][0]
            first_rule.write_bytes(first_rule.read_bytes() + b"\n")
            git("add", "mods")
            git("-c", "user.name=Test", "-c", "user.email=test@example.invalid", "commit", "-qm", "wrong prior")
            wrong = git("rev-parse", "HEAD")
            for rule, _, _, _ in originals:
                rule.write_text(json.dumps(after), encoding="utf-8")
            git("add", "mods")
            git("-c", "user.name=Test", "-c", "user.email=test@example.invalid", "commit", "-qm", "reviewed bindings")
            with self.assertRaisesRegex(ValueError, "protected main"):
                port_modules.render_locked_json_settings(ports, wrong, write=True)
            git("update-ref", "refs/remotes/origin/main", wrong)
            with self.assertRaisesRegex(ValueError, "locked digest"):
                port_modules.render_locked_json_settings(ports, wrong, write=True)
            git("update-ref", "refs/remotes/origin/main", revision)
            reviewed = first_rule.read_bytes()
            first_rule.write_bytes(reviewed + b"\n")
            with self.assertRaisesRegex(ValueError, "current HEAD tracked rule"):
                port_modules.render_locked_json_settings(ports, revision, write=True)
            first_rule.write_bytes(reviewed)
            if os.name != "nt":
                old_mode = first_rule.stat().st_mode & 0o777
                first_rule.chmod(old_mode | 0o100)
                with self.assertRaisesRegex(ValueError, "non-executable"):
                    port_modules.render_locked_json_settings(ports, revision, write=True)
                first_rule.chmod(old_mode)

            # Even an unowned descriptor edit preserving the old projection is not accepted here.
            original_asset = asset.read_bytes()
            part_policy = (asset.parents[4] / "parts-rules.json").read_bytes()
            with self.assertRaisesRegex(ValueError, "projection differs"):
                port_modules.retained_binding_resource(
                    "parts", relative, original_asset, "0" * 64, {"parts-rules.json": part_policy}
                )
            unexpected = originals[0][0].parent / port_settings.provider.RECEIPT
            unexpected.write_bytes(b"{}")
            with self.assertRaisesRegex(ValueError, "policy set changed"):
                port_modules.render_locked_json_settings(ports, revision, write=True)
            unexpected.unlink()
            asset.write_bytes(original_asset.replace(b"demo:extra", b"demo:changed"))
            self.assertEqual(
                port_modules.resource_digest(original_asset, {"hat"}),
                port_modules.resource_digest(asset.read_bytes(), {"hat"}),
            )
            with self.assertRaisesRegex(ValueError, "raw bytes changed"):
                port_modules.render_locked_json_settings(ports, revision, write=True)
            asset.write_bytes(original_asset)
            if os.name != "nt":
                target = root / "same_bytes.json"
                target.write_bytes(original_asset)
                asset.unlink()
                asset.symlink_to(target)
                with self.assertRaisesRegex(ValueError, "linked or indirect"):
                    port_modules.render_locked_json_settings(ports, revision, write=True)
                asset.unlink()
                asset.write_bytes(original_asset)

            third_output = originals[2][1]
            third_output.write_bytes(old_output + b"// edited\n")
            with self.assertRaisesRegex(ValueError, "exact old or complete rendered pair"):
                port_modules.render_locked_json_settings(ports, revision, write=True)
            third_output.write_bytes(old_output)
            for _, output, lock, locked in originals:
                self.assertEqual(output.read_bytes(), old_output)
                self.assertEqual(lock.read_bytes(), locked)

            manifest = root / "render.json"
            manifest.write_text(json.dumps(ports), encoding="utf-8")
            command = ["--render-locked-json-settings", str(manifest), "--prior-commit", revision, "--json"]
            with redirect_stdout(io.StringIO()) as preview:
                self.assertEqual(port_batch.main(command), 1)
            rows = json.loads(preview.getvalue())
            self.assertFalse(rows["fresh_archive_verified"])
            self.assertEqual(len(rows["ports"]), 3)
            self.assertTrue(all(row["changes"] == [port_settings.OUTPUT, port_modules.LOCK] for row in rows["ports"]))
            with redirect_stderr(io.StringIO()), self.assertRaises(SystemExit):
                port_batch.main(command + ["--modules"])
            with self.assertRaisesRegex(ValueError, "port-only"):
                port_modules.render_locked_json_settings([dict(ports[0], jar="opaque.jar")], revision)
            with redirect_stdout(io.StringIO()) as result:
                self.assertEqual(port_batch.main(command + ["--write"]), 0)
            self.assertFalse(json.loads(result.getvalue())["fresh_archive_verified"])
            for _, output, lock, locked in originals:
                self.assertEqual(output.read_bytes(), expected)
                actual, previous = json.loads(lock.read_bytes()), json.loads(locked)
                self.assertEqual(actual["modules"]["settings"]["sha256"], sha(expected))
                del actual["modules"]["settings"]
                del previous["modules"]["settings"]
                self.assertEqual(actual, previous)
            self.assertEqual(asset.read_bytes(), original_asset)
            with redirect_stdout(io.StringIO()) as matched:
                self.assertEqual(port_batch.main(command), 0)
            self.assertTrue(all(not row["changes"] for row in json.loads(matched.getvalue())["ports"]))

            _, output, lock, locked = originals[0]
            complete_lock = lock.read_bytes()
            lock.write_bytes(locked)
            with self.assertRaisesRegex(ValueError, "exact old or complete rendered pair"):
                port_modules.render_locked_json_settings(ports, revision)
            lock.write_bytes(complete_lock)
            # The real original-release JDK path independently produces the same exact output.
            self.assertFalse(port_modules.refresh([dict(ports[0], jar=archive)])[0]["changes"])
            self.assertEqual(output.read_bytes(), expected)

    def test_additive_settings_extension_preserves_tracked_rules_and_native_defaults(self):
        import subprocess
        from unittest.mock import patch

        source = """
import net.neoforged.neoforge.common.ModConfigSpec.*;
class Server {
    final IntValue radius;
    final BooleanValue enabled;
    final DoubleValue scale;
    Server(Builder b) {
        b.push("common");
        radius = b.defineInRange("radius", 3, 1, 10);
        enabled = b.define("enabled", true);
        scale = b.defineInRange("scale", 0.15, 0.0, 1.0);
        b.pop();
    }
}
class Extra {
    final IntValue width;
    Extra(Builder b) {
        b.push("extra");
        width = b.defineInRange("width", 5, 1, 64);
        b.pop();
    }
}
class Third {
    final BooleanValue visible;
    Third(Builder b) {
        b.push("third");
        visible = b.define("visible", false);
        b.pop();
    }
}
"""
        archive = self.jar("additive_startup", source)

        def section(owner, fields):
            return {"owner": "demo/" + owner, "startup_reader": "toml", "startup_scalars": fields}

        def scalar(section, key, rule):
            return {"path": [section, key], "rule": rule}

        radius = scalar("common", "radius", ["i32", 1, 10])
        enabled = scalar("common", "enabled", ["bool"])
        scale = scalar("common", "scale", ["f64", 0.0, 1.0])
        first = section("Server", {"radius": radius})
        second = section("Extra", {"width": scalar("extra", "width", ["i32", 1, 64])})
        third = section("Third", {"visible": scalar("third", "visible", ["bool"])})
        flat = section("Server", {"radius": radius, "enabled": enabled, "scale": scale})
        sections = {"sections": [first, second]}
        appended = {"sections": [first, second, third]}
        self.assertEqual(port_modules.check_settings_extension_policies(first, flat), {"enabled", "scale"})
        self.assertEqual(port_modules.check_settings_extension_policies(sections, appended), {"visible"})
        for before, after in (
            (first, first),
            (first, section("Server", {"enabled": enabled})),
            (first, section("Server", {"radius": scalar("common", "radius", ["i32", 0, 10]),
                                       "enabled": enabled})),
            (first, section("Extra", flat["startup_scalars"])),
            (first, dict(flat, startup_template=True)),
            (first, dict(flat, provider={"unknown": "other"})),
            (first, dict(flat, startup_bindings={})),
            (first, section("Server", {"radius": radius, "enabled": {"rule": ["bool"]}})),
            (sections, {"sections": [second, first, third]}),
            (sections, {"sections": [flat, second, third]}),
            (sections, {"sections": [first, second, first]}),
            (sections, {"sections": [first, second, {"owner": "demo/Third",
                                                   "values": {"visible": ["bool"]}}]}),
        ):
            with self.subTest(after=after), self.assertRaises(ValueError):
                port_modules.check_settings_extension_policies(before, after)

        root = (self.root / "tracked").resolve()
        root.mkdir()

        def git(*args):
            return subprocess.check_output(["git", "-C", str(root), *args], text=True).strip()

        git("init", "-q")
        evidence = port_settings.scan(archive)
        records = []
        entries = []
        with patch.object(port_modules, "ROOT", root):
            for name, before, after in (("flat", first, flat), ("sections", sections, appended)):
                port = root / "mods" / name
                (port / "src").mkdir(parents=True)
                (port / "Cargo.toml").write_text('[package]\nname="demo"\n', encoding="utf-8")
                policy = port / "settings-rules.json"
                policy.write_text(json.dumps(before), encoding="utf-8")
                output = port / port_settings.OUTPUT
                raw = port_settings.module(port_settings.select(evidence, before))
                output.write_bytes(raw)
                entry = {"port": str(port), "jar": archive}
                port_modules.refresh([entry], ["settings"], write=True, explicit=True)
                locked = (port / port_modules.LOCK).read_bytes()
                records.append((policy, after, output, raw, locked))
                entries.append(entry)
            git("add", "mods")
            git("-c", "user.name=Test", "-c", "user.email=test@example.invalid", "commit", "-qm", "prior")
            revision = git("rev-parse", "HEAD")
            # A different tracked blob with identical decoded policy is not the locked rule bytes.
            policy = records[0][0]
            policy.write_bytes(policy.read_bytes() + b"\n")
            git("add", "mods")
            git("-c", "user.name=Test", "-c", "user.email=test@example.invalid", "commit", "-qm", "wrong")
            wrong = git("rev-parse", "HEAD")
            for policy, after, _, _, _ in records:
                policy.write_text(json.dumps(after), encoding="utf-8")

            with self.assertRaisesRegex(ValueError, "exact locked rules"):
                port_modules.refresh(entries, extend_settings=wrong, write=True)
            # Even the unchanged primary and exact old proof cannot bless edited local output.
            output = records[0][2]
            raw = records[0][3]
            output.write_bytes(raw + b"// local edit\n")
            with self.assertRaisesRegex(ValueError, "exact previous settings output"):
                port_modules.refresh(entries, extend_settings=revision, write=True)
            output.write_bytes(raw)

            changed = self.root / "changed_settings.jar"
            changed.write_bytes((self.root / "additive_startup.jar").read_bytes())
            with zipfile.ZipFile(changed, "a") as jar:
                jar.writestr("extra.txt", "altered primary")
            with self.assertRaisesRegex(ValueError, "unchanged primary release"):
                port_modules.refresh([dict(entries[0], jar=str(changed))], extend_settings=revision, write=True)

            preview = port_modules.refresh(entries, extend_settings=revision, jobs=3)
            self.assertTrue(all(row["changes"] for row in preview))
            for _, _, output, raw, locked in records:
                self.assertEqual(output.read_bytes(), raw)
                self.assertEqual((output.parent.parent / port_modules.LOCK).read_bytes(), locked)
            port_modules.refresh(entries, extend_settings=revision, jobs=3, write=True)
            for _, after, output, _, previous_lock in records:
                expected = port_settings.module(port_settings.select(evidence, after))
                self.assertEqual(output.read_bytes(), expected)
                actual = json.loads((output.parent.parent / port_modules.LOCK).read_bytes())
                previous = json.loads(previous_lock)
                del actual["modules"]["settings"]
                del previous["modules"]["settings"]
                self.assertEqual(actual, previous)
            self.assertIn(b"const ENABLED: StartupScalar<bool>", records[0][2].read_bytes())
            self.assertIn(b"const SCALE: StartupScalar<f64>", records[0][2].read_bytes())
            self.assertIn(b"const VISIBLE: StartupScalar<bool>", records[1][2].read_bytes())
            self.assertTrue(all(not row["changes"] for row in port_modules.refresh(entries, jobs=3)))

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
