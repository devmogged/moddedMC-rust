"""Exact literal strength probes and separately locked released argument generation."""

import io
import json
import unittest
import zipfile
from contextlib import redirect_stderr
from pathlib import Path
from tempfile import TemporaryDirectory
from types import SimpleNamespace
from unittest.mock import patch

import port_batch
import port_blocks
import port_factory_strength as strength
import port_materials
import port_native
from port_test_fixture import JavaFixture


class FactoryStrength(JavaFixture):
    def test_review_cases_are_not_ordinary_generated_blocks(self):
        self.compile_fixture({
            "net/neoforged/neoforge/registries/DeferredRegister": """
                import java.util.function.Supplier;
                public class DeferredRegister<T> {
                    public static <T> DeferredRegister<T> createBlocks(String ns) { throw new AssertionError(); }
                    public Object register(String id, Supplier<T> factory) { throw new AssertionError(); }
                }
            """,
            "net/minecraft/world/level/block/state/BlockBehaviour": """
                public class BlockBehaviour {
                    public static class Properties {
                        public static Properties of() { return new Properties(); }
                        public static Properties ofFullCopy(BlockBehaviour b) { return of(); }
                        public Properties strength(float value) { return this; }
                        public Properties strength(float a, float b) { return this; }
                        public Properties dynamic() { return this; }
                        public Properties forceSolidOn() { return this; }
                    }
                }
            """,
            "net/minecraft/world/level/block/Block": """
                public class Block extends net.minecraft.world.level.block.state.BlockBehaviour {
                    public Block(Properties p) {}
                }
            """,
            "net/minecraft/world/level/block/Blocks": "public class Blocks { public static Block WHEAT; }",
            "demo/Registry": """
                import net.minecraft.world.level.block.*;
                import net.minecraft.world.level.block.state.BlockBehaviour.Properties;
                import net.neoforged.neoforge.registries.DeferredRegister;
                class Thin extends Block { Thin(Properties p) { super(p); } }
                class Mutates extends Block { Mutates(Properties p) { super(p.strength(9f)); } }
                class Registry {
                    static final DeferredRegister<Block> B = DeferredRegister.createBlocks("demo");
                    static float amount;
                    static boolean enabled;
                    private static Properties shared() {
                        return Properties.of().forceSolidOn().strength(.5f);
                    }
                    private static Properties dynamicHelper() {
                        return Properties.of().strength(amount);
                    }
                    private static Properties nested() { return shared(); }
                    static {
                        B.register("helper", () -> new Thin(shared()));
                        B.register("helper_dynamic", () -> new Thin(dynamicHelper()));
                        B.register("helper_nested", () -> new Thin(nested()));
                        B.register("helper_mutated", () -> new Mutates(shared()));
                        B.register("single", () -> new Thin(Properties.ofFullCopy(Blocks.WHEAT).strength(.2f)));
                        B.register("pair", () -> new Block(Properties.of().strength(.5f, 6f)));
                        B.register("mutable", () -> new Thin(Properties.of().strength(amount)));
                        B.register("overrides", () -> new Mutates(Properties.of().strength(1f)));
                        B.register("twice", () -> new Thin(Properties.of().strength(1f).strength(2f)));
                        B.register("unknown", () -> new Thin(Properties.of().strength(3f).dynamic()));
                        B.register("conditional", () -> new Thin(Properties.of().strength(enabled ? 1f : 2f)));
                        B.register("dup", () -> new Thin(Properties.of().strength(2f)));
                        B.register("dup", () -> new Thin(Properties.of().strength(3f)));
                    }
                }
            """,
        })
        path = self.root / "fixture.jar"
        with zipfile.ZipFile(path, "w") as jar:
            for file in (self.root / "demo").glob("*.class"):
                jar.write(file, file.relative_to(self.root))
        with patch("port_blocks.templates", return_value=({}, {})):
            _, result = next(port_native.analyze_many([path], ("blocks", "factory_strength")))
            _, default = next(port_native.analyze_many([path], ("blocks",)))
        self.assertEqual(default, {"blocks": result["blocks"]})
        supported, skipped = result["blocks"]
        self.assertFalse(supported)
        checks, review = result["factory_strength"]
        self.assertEqual(set(checks), {"demo:single", "demo:pair", "demo:helper"})
        self.assertEqual(checks["demo:single"]["expected"], dict(hardness=.2, resistance=.2))
        self.assertEqual(checks["demo:pair"]["expected"], dict(hardness=.5, resistance=6))
        self.assertEqual(checks["demo:helper"]["expected"], dict(hardness=.5, resistance=.5))
        self.assertEqual(checks["demo:single"]["factory_strength"]["constructor"], "demo/Thin")
        self.assertEqual(checks["demo:pair"]["factory_strength"]["arguments"], "FF")
        self.assertEqual(set(review), {f"demo:{name}" for name in (
            "mutable", "overrides", "twice", "unknown", "conditional", "dup",
            "helper_dynamic", "helper_nested", "helper_mutated")})
        self.assertEqual(review["demo:dup"], "ambiguous registration")
        self.assertEqual(skipped.keys(), checks.keys() | review.keys())

    def test_locked_literal_strength_arguments_and_initial_generation(self):
        import hashlib
        import subprocess
        from contextlib import redirect_stdout

        import port_modules

        self.compile_fixture({
            "net/minecraft/world/level/block/state/BlockBehaviour": """
                import net.minecraft.core.registries.Registries;
                import net.minecraft.resources.ResourceKey;
                import net.minecraft.world.level.material.MapColor;
                import net.minecraft.world.level.block.SoundType;
                public class BlockBehaviour {
                    public static class Properties {
                        public static Properties of() { return new Properties(); }
                        public static Properties ofFullCopy(BlockBehaviour b) { return of(); }
                        public Properties strength(float a) { return this; }
                        public Properties strength(float a, float b) { return this; }
                        public Properties mapColor(MapColor color) { return this; }
                        public Properties sound(SoundType sound) { return this; }
                        public Properties requiresCorrectToolForDrops() { return this; }
                        public Properties setId(ResourceKey key) { return this; }
                    }
                }
            """,
            "net/minecraft/world/level/block/Block": """
                public class Block extends net.minecraft.world.level.block.state.BlockBehaviour {
                    public Block(Properties p) {}
                }
            """,
            "net/minecraft/world/level/material/MapColor": "public enum MapColor { YELLOW }",
            "net/minecraft/world/level/block/SoundType": "public enum SoundType { STONE }",
            "net/minecraft/resources/Identifier": "public class Identifier {}",
            "net/minecraft/resources/ResourceKey": """
                public class ResourceKey {
                    public static ResourceKey create(ResourceKey registry, Identifier id) { return new ResourceKey(); }
                }
            """,
            "net/minecraft/core/registries/Registries": """
                import net.minecraft.resources.ResourceKey;
                public class Registries { public static final ResourceKey BLOCK = new ResourceKey(); }
            """,
            "outside/Parent": """
                public class Parent extends net.minecraft.world.level.block.Block {
                    public Parent(net.minecraft.world.level.block.state.BlockBehaviour.Properties p) { super(p); }
                }
            """,
            "demo/Strengths": """
                import outside.Parent;
                import net.minecraft.core.registries.Registries;
                import net.minecraft.resources.Identifier;
                import net.minecraft.resources.ResourceKey;
                import net.minecraft.world.level.block.Block;
                import net.minecraft.world.level.block.SoundType;
                import net.minecraft.world.level.block.state.BlockBehaviour.Properties;
                import net.minecraft.world.level.material.MapColor;
                class Paint extends Block {
                    Paint() {
                        super(Properties.of().mapColor(MapColor.YELLOW).requiresCorrectToolForDrops()
                            .strength(1.2f, 4.5f).sound(SoundType.STONE));
                    }
                }
                class Cable extends Block {
                    Cable(Identifier id) {
                        super(Properties.of().strength(.2f).setId(ResourceKey.create(Registries.BLOCK, id)));
                    }
                }
                class Link extends Cable { Link(Identifier id) { super(id); } }
                class Delegated extends Parent {
                    boolean visible = true;
                    int priority = -7;
                    Delegated(Identifier id) {
                        this(Properties.of().strength(.5f).sound(SoundType.STONE)
                            .setId(ResourceKey.create(Registries.BLOCK, id)));
                    }
                    Delegated(Properties p) { super(p); }
                }
                class Derived extends Delegated { Derived(Identifier id) { super(id); } }
                class BadDerived extends Delegated { BadDerived(Identifier id) { super(new Identifier()); } }
                class BadSelfExtra extends Parent {
                    BadSelfExtra(Identifier id) {
                        this(Properties.of().strength(.5f).setId(ResourceKey.create(Registries.BLOCK, id)));
                    }
                    BadSelfExtra(Properties p) { super(p); }
                    BadSelfExtra() { super(Properties.of()); }
                }
                class BadSelfArgument extends Parent {
                    BadSelfArgument(Identifier id) {
                        this(Properties.of().strength(.5f).setId(ResourceKey.create(Registries.BLOCK, new Identifier())));
                    }
                    BadSelfArgument(Properties p) { super(p); }
                }
                class BadSelfForward extends Parent {
                    BadSelfForward(Identifier id) {
                        this(Properties.of().strength(.5f).setId(ResourceKey.create(Registries.BLOCK, id)));
                    }
                    BadSelfForward(Properties p) { super(p.strength(2f)); }
                }
                class BadSelfTail extends Parent {
                    BadSelfTail(Identifier id) {
                        this(Properties.of().strength(.5f).setId(ResourceKey.create(Registries.BLOCK, id)));
                    }
                    BadSelfTail(Properties p) { super(p); change(); }
                    void change() {}
                }
                class BadSelfField extends Parent {
                    boolean visible = true;
                    BadSelfField(Identifier id) {
                        this(Properties.of().strength(.5f).setId(ResourceKey.create(Registries.BLOCK, id)));
                    }
                    BadSelfField(Properties p) { super(p); }
                    void change() { this.visible = false; }
                }
                class Helpers {
                    static boolean toggle;
                    static float value;
                    static Properties stone(Identifier id) {
                        return Properties.of().strength(2f, 6f).sound(SoundType.STONE)
                            .setId(ResourceKey.create(Registries.BLOCK, id));
                    }
                    static Properties dynamic(Identifier id) {
                        return Properties.of().strength(value).setId(ResourceKey.create(Registries.BLOCK, id));
                    }
                    static Properties conditional(Identifier id) {
                        return Properties.of().strength(toggle ? 2f : 6f).setId(ResourceKey.create(Registries.BLOCK, id));
                    }
                }
                class Color {}
                class Name {}
                class ColoredBlock extends Block {
                    ColoredBlock(Properties properties, Color color, Name name) { super(properties); }
                }
                class Relay extends ColoredBlock {
                    Relay(Identifier id, Color color, Name name) { super(Helpers.stone(id), color, name); }
                }
                enum Kind { NORMAL, OTHER }
                class Ids {
                    static final Identifier NORMAL = new Identifier(), OTHER = new Identifier();
                }
                class Provider {}
                class Portable extends Block {
                    Portable(Kind type, Provider provider) {
                        super(Helpers.stone(type == Kind.NORMAL ? Ids.NORMAL : Ids.OTHER));
                    }
                }
                class BadForward extends Cable { BadForward(Identifier id) { super(new Identifier()); } }
                class BadConsumer extends ColoredBlock {
                    BadConsumer(Identifier id, Color color, Name name) {
                        super(Helpers.stone(id).strength(9f), color, name);
                    }
                }
                class BadTwice extends Block {
                    BadTwice() { super(Properties.of().strength(1f).strength(2f)); }
                }
                class BadId extends Block {
                    BadId(Identifier id) {
                        super(Properties.of().strength(.2f).setId(ResourceKey.create(Registries.BLOCK, Ids.OTHER)));
                    }
                }
            """,
        })
        path = self.root / "strength.jar"
        with zipfile.ZipFile(path, "w") as jar:
            for file in sorted((self.root / "demo").glob("*.class")):
                jar.write(file, file.relative_to(self.root))
            jar.writestr("META-INF/neoforge.mods.toml", '[[mods]]\nmodId="demo"\n')
        digest = hashlib.sha256(path.read_bytes()).hexdigest()
        ident = strength.IDENTIFIER
        constructor = f"({ident})V"
        helper = f"({ident}){strength.PROPERTIES}"
        consumer = f"({ident}Ldemo/Color;Ldemo/Name;)V"

        def binding(owner, name, descriptor, parent, emit, consumers=()):
            return dict(owner=owner, method=name, descriptor=descriptor, parent=parent,
                        emit=emit, consumers=list(consumers))

        def child(owner, parent, descriptor, identifier):
            return dict(owner=owner, parent=parent, descriptor=descriptor, identifier=identifier)

        def policy(bindings):
            owners = {row["owner"] for row in bindings.values()}
            owners.update(child["owner"] for row in bindings.values() for child in row["consumers"])
            classes = {owner: hashlib.sha256((self.root / (owner + ".class")).read_bytes()).hexdigest()
                       for owner in sorted(owners)}
            return dict(namespace="demo", classes=classes, bindings=bindings)

        def self_binding(owner, consumers=()):
            return dict(binding(owner, "<init>", constructor, "outside/Parent", ["hardness"], consumers),
                        self_properties=True)

        rules = policy({
            "painting": binding("demo/Paint", "<init>", "()V", port_blocks.BLOCK, ["hardness", "resistance"]),
            "cable": binding("demo/Cable", "<init>", constructor, port_blocks.BLOCK, ["hardness"],
                             [child("demo/Link", "demo/Cable", constructor, "forward")]),
            "delegated": self_binding("demo/Delegated", [
                child("demo/Derived", "demo/Delegated", constructor, "forward"),
            ]),
            "stone": binding("demo/Helpers", "stone", helper, None, ["hardness"], [
                child("demo/Relay", "demo/ColoredBlock", consumer, "parameter"),
                child("demo/Portable", port_blocks.BLOCK, "(Ldemo/Kind;Ldemo/Provider;)V",
                      dict(enum="demo/Kind", field="NORMAL", ids="demo/Ids", normal="NORMAL", other="OTHER")),
            ]),
        })
        generated, values = strength.released_strength_module(path, rules, digest)
        self.assertEqual(values["painting"]["bits"], {"hardness": "3f99999a", "resistance": "40900000"})
        self.assertEqual(values["cable"]["bits"], {"hardness": "3e4ccccd"})
        self.assertEqual(values["stone"]["bits"], {"hardness": "40000000"})
        self.assertEqual(values["delegated"]["bits"], {"hardness": "3f000000"})
        self.assertIn(b"DELEGATED_HARDNESS: f32 = f32::from_bits(0x3f00_0000);", generated)
        self.assertIn(b"PAINTING_HARDNESS: f32 = f32::from_bits(0x3f99_999a);", generated)
        self.assertNotIn(b"STONE_RESISTANCE", generated)
        self.assertNotIn(b"CABLE_RESISTANCE", generated)

        port = self.root / "demo-port"
        (port / "src").mkdir(parents=True)
        (port / "Cargo.toml").write_text('[package]\nname="demo"\nversion="1.0.0"\n', encoding="utf-8")
        (port / "block_strengths-rules.json").write_text(json.dumps(rules), encoding="utf-8")
        preview = port_modules.initial_modules(port, path, ["block_strengths"], expected=digest)
        self.assertEqual(preview["changes"], [strength.OUTPUT])
        self.assertFalse((port / strength.OUTPUT).exists())
        applied = port_modules.initial_modules(port, path, ["block_strengths"], expected=digest, write=True)
        self.assertEqual(applied, preview)
        self.assertEqual((port / strength.OUTPUT).read_bytes(), generated)
        self.assertFalse((port / port_modules.LOCK).exists())
        self.assertEqual(port_modules.initial_modules(port, path, ["block_strengths"], expected=digest)["changes"], [])
        (port / strength.OUTPUT).write_text("// manual edit", encoding="utf-8")
        with self.assertRaisesRegex(ValueError, "refuses local edits"):
            port_modules.initial_modules(port, path, ["block_strengths"], expected=digest, write=True)

        # Additive authority on the same actual synthetic compiled archive.
        root = self.root / "strength-extension-repo"
        locked = root / "mods" / "demo"
        (locked / "src").mkdir(parents=True)
        (locked / "Cargo.toml").write_text('[package]\nname="demo"\nversion="1.0.0"\n', encoding="utf-8")
        rule, output, lock = locked / "block_strengths-rules.json", locked / strength.OUTPUT, locked / port_modules.LOCK

        def write_policy(value):
            rule.write_text(json.dumps(value, indent=2) + "\n", encoding="utf-8")

        prior_policy = policy({"cable": rules["bindings"]["cable"]})
        prior_bytes, prior_proof = strength.released_strength_module(path, prior_policy, digest)
        write_policy(prior_policy)
        previous_rule = rule.read_bytes()
        output.write_bytes(prior_bytes)
        entry = dict(port=str(locked), jar=str(path))
        port_modules.refresh([entry], ("block_strengths",), write=True, explicit=True)
        prior_lock = lock.read_bytes()
        for args in (["init", "-q"], ["add", "mods"],
                     ["-c", "user.name=Test", "-c", "user.email=test@example.invalid",
                      "commit", "-qm", "reviewed strength baseline"]):
            subprocess.run(["git", *args], cwd=root, check=True)
        revision = subprocess.check_output(["git", "rev-parse", "HEAD"], cwd=root).decode().strip()
        # A same-decoded but different tracked policy is not the old locked rule.
        rule.write_bytes(previous_rule + b"\n")
        subprocess.run(["git", "add", "mods"], cwd=root, check=True)
        subprocess.run(["git", "-c", "user.name=Test", "-c", "user.email=test@example.invalid",
                        "commit", "-qm", "changed tracked bytes"], cwd=root, check=True)
        wrong_revision = subprocess.check_output(["git", "rev-parse", "HEAD"], cwd=root).decode().strip()

        with patch.object(port_modules, "ROOT", root):
            write_policy(rules)
            with self.assertRaisesRegex(ValueError, "exact locked rules"):
                port_modules.refresh([entry], extend_block_strengths=wrong_revision, write=True, explicit=True)
            with self.assertRaisesRegex(ValueError, "policy or generator changed"):
                port_modules.refresh([entry], write=True, explicit=True)
            for bad, diagnostic in (
                    (prior_policy, "at least one new binding"),
                    (policy({"painting": rules["bindings"]["painting"]}), "edit or retire"),
                    ({**rules, "namespace": "other"}, "unchanged primary namespace"),
                    ({**rules, "classes": {**rules["classes"], "demo/Cable": "0" * 64}}, "edit or retire"),
                    ({**rules, "bindings": {**rules["bindings"],
                        "cable": {**rules["bindings"]["cable"], "emit": ["resistance"]}}}, "edit or retire"),
                    ({**rules, "classes": {**rules["classes"], "demo/Paint": "0" * 64}}, "class pin")):
                write_policy(bad)
                with self.subTest(strength_extension=bad), self.assertRaisesRegex(ValueError, diagnostic):
                    port_modules.refresh([entry], extend_block_strengths=revision, write=True, explicit=True)
                self.assertEqual(output.read_bytes(), prior_bytes)
                self.assertEqual(lock.read_bytes(), prior_lock)
            write_policy(rules)
            output.write_bytes(prior_bytes + b"\n")
            with self.assertRaisesRegex(ValueError, "cannot reproduce exact previous block_strengths output"):
                port_modules.refresh([entry], extend_block_strengths=revision, write=True, explicit=True)
            self.assertEqual(lock.read_bytes(), prior_lock)
            output.write_bytes(prior_bytes)
            args = [str(path), "--port-dir", str(locked), "--modules", "--json", "--extend-block-strengths", revision]
            with redirect_stdout(io.StringIO()) as report:
                self.assertEqual(port_batch.main(args), 1)
            self.assertEqual(set(json.loads(report.getvalue())[0]["changes"]), {strength.OUTPUT, port_modules.LOCK})
            self.assertEqual(output.read_bytes(), prior_bytes)
            self.assertEqual(lock.read_bytes(), prior_lock)
            with redirect_stdout(io.StringIO()):
                self.assertEqual(port_batch.main([*args, "--write"]), 0)
            self.assertEqual(output.read_bytes(), generated)
            self.assertEqual(port_modules.refresh([entry], explicit=True)[0]["changes"], [])
            old, new = json.loads(prior_lock), json.loads(lock.read_bytes())
            old["modules"].pop("block_strengths")
            new["modules"].pop("block_strengths")
            self.assertEqual(old, new)
            changed = {**values, "cable": {**values["cable"], "bits": {"hardness": "40000000"}}}
            with self.assertRaisesRegex(ValueError, "changed existing released argument proof"):
                port_modules.check_extension(locked, json.loads(lock.read_bytes()),
                                             {"block_strengths_source": changed,
                                              "block_strengths": strength.strength_module(changed)},
                                             {rule: rule.read_bytes()},
                                             ("block_strengths", previous_rule, rule.read_bytes(), None),
                                             (prior_proof, prior_bytes))

        failures = [
            binding("demo/Delegated", "<init>", constructor, "outside/Parent", ["hardness"]),
            self_binding("demo/BadSelfExtra"),
            self_binding("demo/BadSelfArgument"),
            self_binding("demo/BadSelfForward"),
            self_binding("demo/BadSelfTail"),
            self_binding("demo/BadSelfField"),
            self_binding("demo/Delegated", [
                child("demo/BadDerived", "demo/Delegated", constructor, "forward"),
            ]),
            dict(self_binding("demo/Delegated"), self_properties=False),
            dict(binding("demo/Helpers", "stone", helper, None, ["hardness"],
                         [child("demo/Relay", "demo/ColoredBlock", consumer, "parameter")]),
                 self_properties=True),
            binding("demo/BadTwice", "<init>", "()V", port_blocks.BLOCK, ["hardness"]),
            binding("demo/BadId", "<init>", constructor, port_blocks.BLOCK, ["hardness"]),
            binding("demo/Cable", "<init>", constructor, port_blocks.BLOCK, ["hardness"],
                    [child("demo/BadForward", "demo/Cable", constructor, "forward")]),
            binding("demo/Helpers", "stone", helper, None, ["hardness"],
                    [child("demo/BadConsumer", "demo/ColoredBlock", consumer, "parameter")]),
            binding("demo/Helpers", "dynamic", helper, None, ["hardness"],
                    [child("demo/Relay", "demo/ColoredBlock", consumer, "parameter")]),
            binding("demo/Helpers", "conditional", helper, None, ["hardness"],
                    [child("demo/Relay", "demo/ColoredBlock", consumer, "parameter")]),
        ]
        for rule in failures:
            with self.subTest(rule=rule), self.assertRaises(ValueError):
                strength.released_strength_module(path, policy({"bad": rule}), digest)
        broken = policy({"paint": rules["bindings"]["painting"]})
        broken["classes"]["demo/Paint"] = "0" * 64
        with self.assertRaisesRegex(ValueError, "class pin"):
            strength.released_strength_module(path, broken, digest)
        with self.assertRaisesRegex(ValueError, "source or namespace"):
            strength.released_strength_module(path, rules, "0" * 64)

        shadow = self.root / "shadow-strength.jar"
        with zipfile.ZipFile(path) as source, zipfile.ZipFile(shadow, "w") as output:
            for info in source.infolist():
                output.writestr(info, source.read(info))
            name = strength.P + ".class"
            output.write(self.root / name, name)
        with self.assertRaisesRegex(ValueError, "shadows reviewed vanilla"):
            strength.released_strength_module(shadow, rules, hashlib.sha256(shadow.read_bytes()).hexdigest())

        shadow_parent = self.root / "shadow-external-strength-parent.jar"
        with zipfile.ZipFile(path) as source, zipfile.ZipFile(shadow_parent, "w") as output:
            for info in source.infolist():
                output.writestr(info, source.read(info))
            output.write(self.root / "outside/Parent.class", "outside/Parent.class")
        with self.assertRaisesRegex(ValueError, "reviewed external parent"):
            strength.released_strength_module(shadow_parent, rules,
                                              hashlib.sha256(shadow_parent.read_bytes()).hexdigest())

    def test_invalid_constant_or_signature_is_not_an_override(self):
        p = strength.P
        for value, signature in (("nan", "F"), ("inf", "F"), ("-1", "F"), ("1", "I"), ("1", "FF")):
            code = [("NEW", port_blocks.BLOCK), ("DUP",), ("INVOKESTATIC", p, "of", f"()L{p};"),
                    ("FLOAT", value), ("INVOKEVIRTUAL", p, "strength", f"({signature})L{p};"),
                    ("INVOKESPECIAL", port_blocks.BLOCK, "<init>", strength.CTOR), ("ARETURN",)]
            with self.subTest(value=value, signature=signature), self.assertRaises(ValueError):
                strength.literal(code, {})

    def test_collision_geometry_and_sound_arguments_cannot_replace_the_builder(self):
        owner = "demo/Fence"
        call = ("INVOKESPECIAL", owner, "<init>", strength.CTOR)
        geometry = [("FLOAT", str(x)) for x in (1, 1, 16, 16, 24)]
        parent = ("INVOKESPECIAL", port_blocks.BASE + "CrossCollisionBlock", "<init>",
                  f"(FFFFFL{strength.P};)V")
        body = [("ALOAD_0",), *geometry, ("ALOAD_1",), parent, ("RETURN",)]
        self.assertTrue(strength.forwarded(call, {call[1:]: body}))
        self.assertFalse(strength.forwarded(call, {call[1:]: body[:-1] + [("ALOAD_1",), ("RETURN",)]}))
        sound = [("GETSTATIC", "demo/Sounds", "OPEN", "Ljava/util/function/Supplier;"),
                 port_blocks.GET, ("CHECKCAST",)]
        parent = ("INVOKESPECIAL", port_blocks.BASE + "FenceGateBlock", "<init>",
                  f"(L{strength.P};{strength.SOUND_EVENT}{strength.SOUND_EVENT})V")
        body = [("ALOAD_0",), ("ALOAD_1",), *sound, *sound, parent, ("RETURN",)]
        self.assertTrue(strength.forwarded(call, {call[1:]: body}))
        body[2] = ("GETSTATIC", "demo/Sounds", "OPEN", f"L{strength.P};")
        self.assertFalse(strength.forwarded(call, {call[1:]: body}))

    def test_only_literal_values_are_compared_even_with_another_tag_provider(self):
        expected = dict(hardness=.2, resistance=.2)
        row = dict(path="demo:thin", expected=expected, factory_strength={"arguments": "F"})
        groups = [[row]]
        with patch("port_blocks.mining_members", return_value=({"demo:thin"}, True)):
            port_materials.reconcile([row], SimpleNamespace(), [])
        self.assertEqual(row["expected"], dict(hardness=.2, resistance=.2))
        steps = port_materials.commands(groups)
        self.assertLess(steps.index("cmd setblock 1032 239 1032 minecraft:dirt"),
                        steps.index("cmd setblock 1032 240 1032 demo:thin"))
        port_materials.apply_results("  ok: port_materials 0 .2 0 15 1111111 13\n", groups)
        self.assertEqual(row["observed"]["map_color"], 13)
        self.assertEqual(row["differences"], ["resistance"])
        self.assertEqual(row["status"], "differs")

    def test_reviewed_material_policy_keeps_one_ordinary_probe(self):
        with TemporaryDirectory() as directory:
            port = Path(directory)
            (port / "material-rules.json").write_text(json.dumps({"namespace": "demo"}))
            entries = [{"port": str(port), "jar": "fixture.jar"}]
            release = SimpleNamespace(issues={}, data={}, sha256="0" * 64)
            literal_row = dict(path="demo:thin", expected=dict(hardness=.2, resistance=.2),
                               factory_strength={"arguments": "F"})
            data = {"blocks": ({}, {"demo:thin": "unsupported factory"}),
                    "factory_strength": ({"demo:thin": literal_row}, {})}
            spec = {"thin": dict(hardness=.2, resistance=.2)}
            with (patch("port_native.analyze_many", return_value=()),
                  patch("port_probe.stage_releases", return_value=[({}, release, data)]),
                  patch("port_registrate.material_specs", return_value=spec),
                  patch("port_blocks.mining_members", return_value=(set(), True)),
                  patch("port_materials.build", side_effect=lambda _, checks: [[row] for row in checks])):
                reports, groups = port_materials.prepare(entries, port, {}, ["demo:thin"], [],
                                                          factory_strength=True)
            self.assertEqual(len(groups), 1)
            self.assertEqual(groups[0][0]["path"], "demo:thin")
            self.assertNotIn("factory_strength", groups[0][0])
            self.assertEqual(reports[0]["review"]["demo:thin"], "unsupported factory")

    def test_cli_opt_in_requires_material_probe(self):
        error = io.StringIO()
        with redirect_stderr(error), self.assertRaises(SystemExit):
            port_batch.parse_args(["demo.json", "--factory-strength"])
        self.assertIn("--factory-strength requires --verify-blocks", error.getvalue())
        _, args, _ = port_batch.parse_args(["demo.json", "--verify-blocks", "local"])
        self.assertFalse(args.factory_strength)
        with self.assertRaisesRegex(ValueError, "block declarations"):
            next(port_native.analyze_many([], ("factory_strength",)))


if __name__ == "__main__":
    unittest.main()
