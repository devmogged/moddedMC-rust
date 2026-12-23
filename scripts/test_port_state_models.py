"""Inspect and regenerate real release blockstates without running a mod."""

import hashlib
import io
import json
import tempfile
import unittest
import zipfile
from contextlib import redirect_stdout
from pathlib import Path
from unittest.mock import patch

import port_art_trial
import port_jar
import port_model_report
import port_modules
import port_state_models as models


class StateModels(unittest.TestCase):
    def setUp(self):
        self.root = Path(self.enterContext(tempfile.TemporaryDirectory())).resolve()
        self.rules = {"demo:*lamp": ["lit=false", "lit=true"]}

    def jar(self, name="before", *, color="red", extra=True, art=True):
        jar = self.root / (name + ".jar")
        with zipfile.ZipFile(jar, "w") as z:
            def add(path, data):
                z.writestr(f"assets/demo/{path}.json", json.dumps(data))

            z.writestr("fabric.mod.json", '{"id":"demo"}')
            off, on = {"model": "minecraft:block/stone"}, {"model": f"demo:block/{color}"}
            add("blockstates/lamp", {"variants": {"lit=false": off, "lit=true": on}})
            if extra:
                add("blockstates/wall_lamp", {"multipart": [
                    {"when": {"lit": "true"}, "apply": on},
                    {"when": {"lit": "false"}, "apply": off},
                ]})
            add("models/block/" + color, {"parent": "demo:block/base"})
            add("models/block/base", {"parent": "minecraft:block/cube_all", "textures": {"all": "demo:block/glass"}})
            if art:
                z.writestr("assets/demo/textures/block/glass.png", b"\x89PNG\r\n\x1a\n")
        return str(jar)

    def test_portable_collar_extracts_released_shapes_and_refuses_a_different_curve(self):
        controller, renderer, movement = "example/Owner", "example/Renderer", "example/Movement"
        lerp, chaser = models._LERP, models._CHASER
        signature = f"L{lerp};"
        timer = ("GETFIELD", controller, "transferTimer", "I")
        chase = ("INVOKEVIRTUAL", lerp, "chase", f"(DDL{chaser};){signature}")
        aim = (("DOUBLE", "0.125"), ("GETSTATIC", chaser, "LINEAR", f"L{chaser};"), chase, ("POP",))
        motion = {(controller, "isConnected", "()Z"): [
            ("INSTANCE",), ("LOAD", "0"),
            ("INVOKEVIRTUAL", controller, "getTransferTimeout", "()Ljava/lang/Integer;"),
            ("INVOKEVIRTUAL", "java/lang/Integer", "intValue", "()I"),
            ("STORE", "1"), ("LOAD", "0"), timer, ("INT", "6"), ("IF_ICMPLT", "16"),
            ("LOAD", "0"), timer, ("LOAD", "1"), ("INT", "6"), ("IADD",),
            ("IF_ICMPGT", "16"), ("INT", "1"), ("GOTO", "17"), ("INT", "0"), ("IRETURN",)],
            (controller, "getExtensionDistance", "(F)F"): [
                ("INSTANCE",), ("LOAD", "0"),
                ("GETFIELD", controller, "connectionAnimation", signature), ("LOAD", "1"),
                ("INVOKEVIRTUAL", lerp, "getValue", "(F)F"), ("F2D",), ("DOUBLE", "3.0"),
                ("INVOKESTATIC", "java/lang/Math", "pow", "(DD)D"), ("LOAD", "0"),
                ("GETFIELD", controller, "distance", "F"), ("F2D",), ("DMUL",),
                ("DOUBLE", "4.0"), ("DDIV",), ("D2F",), ("FRETURN",)],
            (movement, "findInterface", "(Ljava/lang/Object;)Z"): [
                ("INVOKEVIRTUAL", controller, "getConnectionDistance", "()F"),
                ("FLOAT", "4.0"), ("FDIV",), ("F2D",), *aim],
            (movement, "reset", "(Ljava/lang/Object;)V"): [
                ("PUTFIELD", "example/Context", "stall", "Z"), ("LOAD", "1"),
                ("INVOKESTATIC", movement, "getAnimation", f"(Ljava/lang/Object;){signature}"),
                ("DOUBLE", "0.0"), *aim],
            (renderer, "render", "(Lnet/minecraft/world/level/block/state/BlockState;ZF)V"): [
                ("LOAD", "5"), ("FLOAT", "0.0"), ("LOAD", "2"), ("FLOAT", "0.625"),
                ("FMUL",), ("FLOAT", "0.25"), ("FADD",), ("FLOAT", "0.0"), models._TRANSLATE,
                ("POP",), ("LOAD", "6"), ("FLOAT", "0.0"), ("LOAD", "2"), ("FLOAT", "0.0"),
                models._TRANSLATE, ("POP",)],
        }
        self.assertEqual(models.collar_motion(motion, controller, renderer, movement), {
            "ramp": 6, "exponent": 3.0, "divisor": 4.0, "step": 0.125, "scale": 0.625, "offset": 0.25,
        })
        motion[controller, "getExtensionDistance", "(F)F"][7] = ("INVOKESTATIC", "example/Curve", "custom", "(DD)D")
        with self.assertRaisesRegex(ValueError, "unverified portable collar motion"):
            models.collar_motion(motion, controller, renderer, movement)

    def test_partial_id_uses_literal_factory_and_leaves_unowned_display_aliases(self):
        owner = "example/models/Parts"
        names = "example/mod/Example"
        partial = "dev/engine_room/flywheel/lib/model/baked/PartialModel"
        ident = "net/minecraft/resources/ResourceLocation"
        string = "Ljava/lang/String;"
        part, location = f"L{partial};", f"L{ident};"
        init = (owner, "<clinit>", "()V")
        helper = (owner, "block", f"({string}){part}")
        as_resource = (names, "asResource", f"({string}){location}")
        symbol = "PORT_MIDDLE"
        declaration = [
            ("STATIC",), ("STRING", "port/block_middle"), ("INVOKESTATIC", *helper),
            ("PUTSTATIC", owner, symbol, part), ("RETURN",),
        ]
        body = [
            ("STATIC",), ("LOAD", "0"), ("CONCAT", "block/$"), ("INVOKESTATIC", *as_resource),
            ("INVOKESTATIC", partial, "of", f"({location}){part}"), ("ARETURN",),
        ]
        identifier = [
            ("STATIC",), ("STRING", "example"), ("LOAD", "0"),
            ("INVOKESTATIC", ident, "fromNamespaceAndPath", f"({string}{string}){location}"), ("ARETURN",),
        ]
        tables = {init: declaration, helper: body, as_resource: identifier,
                  (owner, "<fields>", "-"): [("STATIC", symbol, part)]}
        self.assertEqual(models.literal_partial(tables, owner, symbol), "example:block/port/block_middle")
        with self.assertRaisesRegex(ValueError, "unverified partial model"):
            models.literal_partial({**tables, helper: body[:2] + [("CONCAT", "block/$$")] + body[3:]}, owner, symbol)
        with self.assertRaisesRegex(ValueError, "unverified partial model"):
            models.literal_partial({**tables, init: declaration[:1] + [("GOTO", "4")] + declaration[1:]}, owner, symbol)
        with self.assertRaisesRegex(ValueError, "unverified partial model"):
            models.literal_partial({**tables, as_resource: identifier[:2] + [("POP",)] + identifier[2:]}, owner, symbol)
        chosen = {"example:port": {"mode": "renderer", "parts": {"middle": "example:block/port/block_middle"}}}
        generated = models.partial_models_module(chosen)
        self.assertIn(b'"example:moddedmc/parts/port/middle"', generated)
        prior = {"other": {"obj": "example:models/other.obj"}, "port/middle": "bad:block/model"}
        projected = json.loads(models.partial_descriptor(json.dumps(prior).encode(), chosen))
        self.assertEqual(projected, {**prior, "port/middle": "example:block/port/block_middle"})
        stable = json.dumps(projected, separators=(",", ":")).encode()
        self.assertEqual(models.partial_descriptor(stable, chosen), stable)
        scoped = models.partial_aliases(chosen)
        unrelated = json.dumps({**projected, "new/part": {"obj": "example:models/other.obj"}}).encode()
        owned = json.dumps({**projected, "port/middle": "example:block/modified"}).encode()
        self.assertEqual(models.partial_projection(stable, scoped), models.partial_projection(unrelated, scoped))
        self.assertNotEqual(models.partial_projection(stable, scoped), models.partial_projection(owned, scoped))

    def test_posed_released_cartesian_variants_share_rotation_table(self):
        axes = {"direction": ["up_east", "west"], "active": ["true", "false"]}
        table = {
            f"direction={face},active={active}": {"model": f"example:block/{active}", "x": -90 if face == "up_east" else 0, "y": 90}
            for face in axes["direction"] for active in axes["active"]
        }
        states = models.posed_selectors({"variants": table}, axes)
        self.assertEqual(states["active=true,direction=up_east"], ("example:block/true", 270, 90))
        other = {key: (model + "_blue", x, y) for key, (model, x, y) in states.items()}
        generated = "\n".join(models.pose_module({"example:red": states, "example:blue": other}))
        self.assertEqual(generated.count('"active=true,direction=up_east"'), 1)
        self.assertIn('"example:block/false_blue"', generated)
        bad = dict(table)
        bad["active=true,direction=up_east"] = bad["direction=up_east,active=true"]
        for invalid in (bad, dict(list(table.items())[1:]),
                        table | {"unknown=1,direction=up_east": {"model": "example:block/missing"}}):
            with self.subTest(invalid=list(invalid)), self.assertRaises(ValueError):
                models.posed_selectors({"variants": invalid}, axes)
        for ref in ([{"model": "example:block/one"}], {"model": "example:block/one", "weight": 4},
                    {"model": "example:block/one", "uvlock": True}, {"model": "example:block/one", "y": 45},
                    {"model": "moddedmc:block/placeholder"}):
            with self.subTest(ref=ref), self.assertRaises(ValueError):
                models.posed_selectors({"variants": table | {next(iter(table)): ref}}, axes)

    def test_release_update_only_replaces_reviewed_rust(self):
        before = self.jar()
        source = models.scan(before, ["demo:*lamp"])
        self.assertEqual(source["rules"], self.rules)
        chosen = models.select(before, self.rules)
        self.assertEqual(models.summary(chosen), {"blocks": 2, "states": 4, "assets": 3})
        port = self.root / "port"
        (port / "src").mkdir(parents=True)
        (port / "Cargo.toml").write_text('[package]\nname="demo"\n')
        (port / models.RULES).write_text(json.dumps(self.rules))
        rust = port / models.OUTPUT
        rust.write_bytes(models.module(chosen))
        hand = port / "src/lib.rs"
        hand.write_text("mod release_models;\n")
        row = dict(port=str(port), jar=before)
        port_modules.refresh([row], ["models"], explicit=True, write=True)
        with self.assertRaisesRegex(ValueError, "block membership"):
            port_modules.refresh([dict(row, jar=self.jar("retired", extra=False), against=before)],
                                 explicit=True, write=True)
        self.assertIn("demo:block/red", rust.read_text())
        port_modules.refresh([dict(row, jar=self.jar("after", color="blue"), against=before)],
                             explicit=True, write=True)
        self.assertIn('"lit=true" => "demo:block/blue"', rust.read_text())
        self.assertNotIn("demo:block/red", rust.read_text())
        self.assertEqual(hand.read_text(), "mod release_models;\n")

    def test_release_domains_emit_numeric_properties_and_reviewed_enum_order(self):
        jar = self.jar(extra=False)
        with zipfile.ZipFile(jar, "a") as z:
            z.writestr("assets/demo/blockstates/meter.json", json.dumps({"variants": {
                f"level={level}": {"model": "minecraft:block/stone"} for level in (0, 2, 10)
            }}))
        policy = {
            "demo:lamp": {"states": ["lit=true", "lit=false"], "domain": "enum"},
            "demo:meter": {"states": ["level=0", "level=10", "level=2"], "domain": "numeric"},
        }
        out = models.module(models.select(jar, policy)).decode()
        self.assertIn('pub(crate) enum Lit {', out)
        self.assertIn('pub(crate) const ALL: [Self; 2] = [Self::True, Self::False];', out)
        self.assertIn('Self::False => "lit=false"', out)
        self.assertIn('pub(crate) const VALUES: [u8; 3] = [0, 2, 10];', out)
        self.assertIn('10 => "level=10"', out)
        self.assertIn('"level=10" => "minecraft:block/stone"', out)
        self.assertIn('_ => return None', out)
        policy["demo:lamp"]["domain"] = "numeric"
        with self.assertRaisesRegex(ValueError, "numeric.*u8"):
            models.select(jar, policy)

    def test_multipart_validates_inherited_layer_and_generates_local_registrations(self):
        jar = self.jar(extra=False)
        with zipfile.ZipFile(jar, "a") as z:
            def add(path, data):
                z.writestr(f"assets/demo/{path}.json", json.dumps(data))

            child = {"parent": "demo:block/part", "textures": {"skin": "demo:block/glass"}}
            add("models/block/body", child)
            add("models/block/branch", child)
            add("models/block/part", {"textures": {"particle": "#skin"}, "elements": [{
                "from": [4, 0, 4], "to": [12, 4, 12],
                "faces": {"up": {"texture": "#skin", "uv": [1, 2, 5, 6]},
                          "north": {"texture": "#skin", "cullface": "north"}}
            }]})
            add("blockstates/pipe", {"multipart": [
                {"apply": {"model": "demo:block/body"}},
                {"when": {"open": "true"}, "apply": {"model": "demo:block/branch", "x": 90}},
            ]})
        local = models.select(jar, {"demo:pipe": {"multipart": {
            "axes": {"open": ["false", "true"]}, "local": "minecraft:block/stone"}}})
        self.assertEqual(local["blocks"]["demo:pipe"], {
            "open=false": "minecraft:block/stone", "open=true": "minecraft:block/stone"})
        self.assertEqual(local["model_fallbacks"], {})
        self.assertEqual(local["local_multipart"], {"demo:pipe": "minecraft:block/stone"})
        native = models.module(local)
        self.assertIn(b'content.set_multipart_model(registry, "demo:pipe")?', native)
        self.assertNotIn(b"open=true", native)
        fallback = models.select(jar, {"demo:pipe": {"multipart": {
            "axes": {"open": ["false", "true"]}, "local": "minecraft:block/stone",
            "missing_models": ["block/body"]}}})
        self.assertEqual(len(fallback["model_fallbacks"]), 1)
        data = fallback["model_fallbacks"]["resources/assets/demo/moddedmc/block_model_fallbacks.json"]
        self.assertEqual(json.loads(data), {"block/body": "minecraft:block/stone"})
        extended = models.select(jar, {"demo:pipe": {"multipart": {
            "axes": {"open": ["false", "true"]}, "local": "minecraft:block/stone", "native": {"open": ["service"]}}}})
        data = extended["model_fallbacks"]["resources/assets/demo/moddedmc/multipart_native.json"]
        self.assertEqual(json.loads(data), {"pipe": {"open": ["service"]}})
        states = extended["blocks"]
        rows = [({"open": key.split("=")[1]}, value) for key, value in states["demo:pipe"].items()]
        rows.append(({"open": "service"}, "demo:block/legacy"))
        allowed = models.compare(states, {"demo:pipe": rows}, extended["native_extensions"])
        self.assertEqual(allowed["unbound_states"], ["demo:pipe[open=service]"])
        self.assertEqual(allowed["failed_blocks"], [])
        self.assertEqual(models.compare(states, {"demo:pipe": rows})["failed_blocks"], ["demo:pipe"])

        # Exercise the real write path: no combination can stage source art.
        assets = "resources/assets/demo/moddedmc/"
        for keep_native, keep_fallback in [(False, False), (True, False), (False, True), (True, True)]:
            with self.subTest(native=keep_native, fallback=keep_fallback):
                port = self.root / f"port-{keep_native}-{keep_fallback}"
                port.mkdir()
                policy = {"axes": {"open": ["false", "true"]}, "local": "minecraft:block/stone"}
                resources = set()
                if keep_native:
                    policy["native"] = {"open": ["service"]}
                    resources.add(assets + "multipart_native.json")
                if keep_fallback:
                    policy["missing_models"] = ["block/body"]
                    resources.add(assets + "block_model_fallbacks.json")
                (port / models.RULES).write_text(json.dumps({"demo:pipe": {"multipart": policy}}))
                with patch("sys.argv", ["port_state_models", str(jar), "--port", str(port), "--write"]):
                    with redirect_stdout(io.StringIO()):
                        self.assertEqual(models.main(), 0)
                self.assertEqual({p.relative_to(port).as_posix() for p in port.rglob("*") if p.is_file()},
                                 {models.OUTPUT, models.RULES, *resources})

    def test_multipart_leaves_unsupported_layers_unported(self):
        jar = self.jar("no_composite", extra=False)
        layer = {"model": "demo:block/red"}
        choices = [
            ("weighted", [{"apply": [layer, layer]}], "without weights"),
            ("array", [{"apply": [layer]}], "without weights"),
            ("uvlock", [{"apply": dict(layer, uvlock=True)}], "uvlock"),
            ("unreviewed", [{"when": {"open": "true|false"}, "apply": layer}], "reviewed values"),
            ("rotate", [{"apply": dict(layer, y=12)}], "quarter turns"),
            ("no_empty", [{"when": {"open": "true"}, "apply": layer}], "missing.*layers"),
        ]
        with zipfile.ZipFile(jar, "a") as z:
            for name, rules, _ in choices:
                z.writestr(f"assets/demo/blockstates/{name}.json", json.dumps({"multipart": rules}))
        for name, _, error in choices:
            with self.subTest(name=name), self.assertRaisesRegex(ValueError, error):
                models.select(jar, {f"demo:{name}": {"multipart": {"axes": {"open": ["true", "false"]}, "local": "minecraft:block/stone"}}})

    def test_domain_rejects_ambiguous_families_and_names(self):
        jar = self.jar(extra=True)
        with self.assertRaisesRegex(ValueError, "inconsistent enum domain"):
            models.select(jar, {
                "demo:lamp": {"states": ["lit=true", "lit=false"], "domain": "enum"},
                "demo:wall_lamp": {"states": ["lit=false", "lit=true"], "domain": "enum"},
            })
        with zipfile.ZipFile(jar, "a") as z:
            z.writestr("assets/demo/blockstates/owner.json", json.dumps({"variants": {
                "owner=self": {"model": "minecraft:block/stone"}
            }}))
        with self.assertRaisesRegex(ValueError, "Rust variant"):
            models.select(jar, {"demo:owner": {"states": ["owner=self"], "domain": "enum"}})

    def test_incomplete_art_policy_and_source_drift_fail(self):
        jar = self.jar()
        with self.assertRaisesRegex(ValueError, "release changed"):
            models.select(jar, self.rules, expected="0" * 64)
        with self.assertRaisesRegex(ValueError, "state selectors"):
            models.select(jar, {"demo:lamp": ["lit=true"]})
        with self.assertRaisesRegex(ValueError, "multiply selected"):
            models.select(jar, dict(self.rules, **{"demo:lamp": ["lit=false", "lit=true"]}))
        with self.assertRaisesRegex(ValueError, "missing assets/demo/textures/block/glass.png"):
            models.select(self.jar("missing", art=False), self.rules)

    def lamp_range(self, name, *, threshold=0.25, implementation=b"reviewed", branch="demo:block/red"):
        jar = self.jar(name, extra=False)
        with zipfile.ZipFile(jar, "a") as z:
            z.writestr("demo/Meter.class", implementation)
            z.writestr("assets/demo/items/lamp.json", json.dumps({"model": {
                "type": "minecraft:range_dispatch", "property": "demo:charge",
                "entries": [{"threshold": threshold, "model": {"type": "minecraft:model", "model": branch}}],
                "fallback": {"type": "minecraft:model", "model": "minecraft:block/stone"}}}))
        return jar

    def lamp_rules(self):
        return {"demo:*lamp": {"states": self.rules["demo:*lamp"], "item_range": {
            "property": "demo:charge", "key": "charge", "empty": 0, "capacity_index": 1,
            "classes": {"demo/Meter.class": hashlib.sha256(b"reviewed").hexdigest()}}}}

    def test_item_ranges_require_reviewed_code_and_ordered_state_models(self):
        rules = self.lamp_rules()
        suggested = models.scan(self.lamp_range("suggest"), ["demo:*lamp"],
                                suggest_range=("charge", 1, 0, ["demo.Meter"]))
        self.assertEqual(suggested["rules"], rules)
        with self.assertRaisesRegex(ValueError, "missing item property class"):
            models.scan(self.lamp_range("missing_class"), ["demo:*lamp"],
                        suggest_range=("charge", 1, 0, ["demo.Other"]))
        for reason, args in [
            ("property class", {"implementation": b"different getter"}),
            ("branch model", {"branch": "minecraft:block/stone"}),
            ("threshold", {"threshold": True}),
            ("threshold", {"threshold": 1e-60}),
        ]:
            with self.subTest(args=args), self.assertRaisesRegex(ValueError, reason):
                models.select(self.lamp_range("invalid", **args), rules)
        jar = self.jar("no_range", extra=False)
        with zipfile.ZipFile(jar, "a") as z:
            z.writestr("demo/Meter.class", b"reviewed")
        with self.assertRaisesRegex(ValueError, "missing release item"):
            models.select(jar, rules)

    def test_refresh_updates_item_thresholds_but_refuses_local_resource_edits(self):
        port = self.root / "demo"
        port.mkdir()
        (port / "Cargo.toml").write_text('[package]\nname="demo"\n')
        (port / models.RULES).write_text(json.dumps(self.lamp_rules()))

        def entry(jar):
            return dict(port=str(port), jar=jar, sha256=hashlib.sha256(Path(jar).read_bytes()).hexdigest())

        before = entry(self.lamp_range("old"))
        after = entry(self.lamp_range("new", threshold=0.75))
        chosen = models.select(before["jar"], self.lamp_rules())
        path = port / "resources/assets/demo/moddedmc/item_definitions/lamp.json"
        definition = chosen["definitions"][path.relative_to(port).as_posix()]
        port_jar.write_files({port / models.OUTPUT: models.module(chosen), path: definition})
        _, receipt, _ = port_modules.prepare(port, before, None, {"models"})
        port_jar.write_files(receipt)
        _, refresh, _ = port_modules.prepare(port, after, before, set())
        self.assertEqual(set(refresh), {path, port / port_modules.LOCK})
        model = json.loads(refresh[path])["model"]
        self.assertEqual(model["property"], "moddedmc:block_entity_fraction")
        self.assertEqual(model["capacity_index"], 1)
        self.assertEqual(model["entries"][0]["threshold"], 0.75)
        path.write_text("manual edit")
        with self.assertRaisesRegex(ValueError, "locally edited"):
            port_modules.prepare(port, after, before, set())
        self.assertEqual(path.read_text(), "manual edit")

    def test_ambiguous_layers_and_nontrivial_geometry_need_review(self):
        model = {"model": "demo:block/test"}
        part = {"when": {"lit": "true"}, "apply": model}
        for value in [
            {"multipart": [part, part]},
            {"multipart": [part, {"apply": model}]},
            {"multipart": [part, dict(part, when={"armed": "true"})]},
            {"multipart": [dict(part, when={"lit": "true|false"})]},
            {"variants": {"lit=true": [model, model]}},
            {"variants": {"lit=true": dict(model, x=90)}},
            {"variants": {"lit=true": {"model": "demo:block/../test"}}},
            {"variants": {"lit=true": model, "": model}},
        ]:
            with self.subTest(value=value), self.assertRaises(ValueError):
                models.selectors(value)
        self.assertEqual(models.selectors({"variants": {"": model}}), {"": "demo:block/test"})

    def test_native_report_checks_each_binding_even_with_identical_model_roots(self):
        (self.root / models.RULES).write_text(json.dumps(self.rules))
        expected, extensions = port_art_trial.state_expectations({"demo": (self.root, [self.jar()])}, ["demo:lamp"])
        self.assertEqual(set(expected), {"demo:lamp"})
        self.assertEqual(extensions, {})
        off, on = "minecraft:block/stone", "demo:block/red"
        path = self.root / "native-models.json"
        entries = [[{"lit": "false", "mode": "auto"}, off],
                   [{"lit": "true", "mode": "auto"}, on],
                   [{"lit": "true", "mode": "manual"}, off],
                   [{"facing": "south"}, off]]

        def report():
            path.write_text(json.dumps(dict(version=2, pack_sha256="1" * 64, packaged_only=True,
                                            blocks={"demo:lamp": [on, off]}, states={"demo:lamp": entries},
                                            special={}, items={}, chests={})))
            return port_model_report.selection(path, ["demo:lamp"], "1" * 64)[0]["states"]

        checks = models.compare(expected, report())
        self.assertEqual(checks["mismatched"], [
            dict(state="demo:lamp[lit=true,mode=manual]", expected=on, actual=off)])
        self.assertEqual(checks["unbound_states"], ["demo:lamp[facing=south]"])
        self.assertEqual(checks["failed_blocks"], ["demo:lamp"])
        entries[2][1] = on
        self.assertEqual(models.compare(expected, report())["matched_states"], 3)
        self.assertEqual(models.compare(expected, report())["failed_blocks"], [])
        entries.pop(0)
        self.assertEqual(models.compare(expected, report())["missing"], ["demo:lamp[lit=false]"])
        entries.append([{"mode": "manual", "lit": "true"}, on])
        with self.assertRaisesRegex(ValueError, "duplicate native model state"):
            report()
        entries[-1] = [{"lit": "false"}, "demo:block/unregistered"]
        with self.assertRaisesRegex(ValueError, "invalid native model state"):
            report()


if __name__ == "__main__":
    unittest.main()
