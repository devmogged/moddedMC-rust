"""Inspect and regenerate real release blockstates without running a mod."""

import hashlib
import io
import json
import subprocess
import tempfile
import unittest
import zipfile
from contextlib import redirect_stdout
from pathlib import Path
from unittest.mock import patch
from port_test_fixture import JavaFixture

import port_art_trial
import port_batch
import port_item_maps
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

    def test_retained_native_pose_rows_keep_immutable_resources_and_reproduce_ordinary_models(self):
        from test_port_fast_tooling import PackModTests

        PackModTests()._with_isolated_git_fixture(self._exercise_native_pose_rows)

    def _exercise_native_pose_rows(self, root):
        port = root / "mods/demo"
        (port / "src").mkdir(parents=True)
        jar = self.root / "native-poses.jar"

        def raw(value):
            return json.dumps(value).encode()

        def git(*args):
            return subprocess.check_output(["git", "-C", str(root), *args], text=True).strip()

        def commit(message):
            git("add", "mods")
            git("-c", "user.name=Test", "-c", "user.email=test@example.invalid", "commit", "-qm", message)
            return git("rev-parse", "HEAD")

        motor_axes = {"facing": ["down", "up"]}
        grid_axes = {"direction": ["up_east", "west"], "active": ["true", "false"]}
        with zipfile.ZipFile(jar, "w") as archive:
            archive.writestr("fabric.mod.json", '{"id":"demo","version":"1"}')
            for name in ("red_motor", "blue_motor"):
                archive.writestr(f"assets/demo/blockstates/{name}.json", raw({"variants": {
                    f"facing={face}": {"model": "minecraft:block/stone", "x": x}
                    for face, x in (("down", 180), ("up", 0))
                }}))
            archive.writestr("assets/demo/blockstates/control_grid.json", raw({"variants": {
                f"direction={face},active={active}": {
                    "model": "minecraft:block/stone" if active == "false" else "minecraft:block/gold_block",
                    "x": -90 if face == "up_east" else 0, "y": 90}
                for face in grid_axes["direction"] for active in grid_axes["active"]
            }}))
            archive.writestr("assets/demo/blockstates/pipe.json", raw({"multipart": [
                {"apply": {"model": "minecraft:block/stone"}}
            ]}))
            archive.writestr("assets/demo/blockstates/oak.json", "{}")
            archive.writestr("data/demo/tags/item/woods.json", raw({"values": ["demo:oak"]}))
            archive.writestr("data/" + port_item_maps.FUEL, raw({
                "values": {"#demo:woods": {"burn_time": 200}}}))
        before = {
            "demo:*motor": {"posed_axes": motor_axes},
            "demo:*grid": {"posed_axes": grid_axes},
            "demo:pipe": {"multipart": {"axes": {"open": ["false", "true"]},
                                       "local": "minecraft:block/stone", "native": {"open": ["service"]}}},
        }
        motors = {"patterns": ["demo:*motor"], "order": ["facing=up", "facing=down"], "face": "facing"}
        grids = {"patterns": ["demo:*grid"],
                 "order": ["active=false,direction=west", "active=true,direction=west",
                           "active=false,direction=up_east", "active=true,direction=up_east"],
                 "face": "direction", "flag": "active"}
        groups = {"MOTOR_NATIVE_POSE_ROWS": motors, "GRID_NATIVE_POSE_ROWS": grids}
        after = dict(before, native_pose_rows=groups)
        chosen = models.select(str(jar), before)
        old_rust = models.module(chosen)
        new_rust = models.module(models.select(str(jar), after))
        self.assertEqual(models.retained_poses(old_rust), chosen["poses"])
        self.assertEqual(models.render_locked_native_pose_rows(old_rust, before, after), new_rust)
        self.assertTrue(new_rust.startswith(old_rust))
        suffix = new_rust[len(old_rust):]
        self.assertIn(b'pub(crate) const MOTOR_NATIVE_POSE_ROWS: [(u8, &str); 2] = [\n'
                      b'    (1, "facing=up"),\n    (0, "facing=down"),\n];', suffix)
        self.assertIn(b'pub(crate) const GRID_NATIVE_POSE_ROWS: [(u8, bool, &str); 4] = [\n'
                      b'    (4, false, "active=false,direction=west"),\n'
                      b'    (4, true, "active=true,direction=west"),\n'
                      b'    (1, false, "active=false,direction=up_east"),\n'
                      b'    (1, true, "active=true,direction=up_east"),\n];', suffix)
        for invalid in (dict(motors, order=["facing=up", "facing=up"]),
                        dict(motors, order=["facing=down"]),
                        dict(motors, order=["facing=up", "facing=south"]),
                        dict(motors, face="direction"), dict(motors, patterns=["demo:pipe"])):
            policy = dict(before, native_pose_rows={**groups, "MOTOR_NATIVE_POSE_ROWS": invalid})
            with self.subTest(invalid=invalid), self.assertRaises(ValueError):
                models.render_locked_native_pose_rows(old_rust, before, policy)
        with self.assertRaises(ValueError):
            models.render_locked_native_pose_rows(old_rust, before, dict(after, extra=[]))
        with self.assertRaises(ValueError):
            models.render_locked_native_pose_rows(new_rust, before, after)
        invalid_rust = old_rust.replace(b'=> (0, 180, 0),', b'=> (99, 180, 0),', 1)
        self.assertNotEqual(invalid_rust, old_rust)
        with self.assertRaises(ValueError):
            models.retained_poses(invalid_rust)
        with self.assertRaisesRegex(ValueError, "exact complete"):
            models.native_pose_rows(dict(after, native_pose_rows={
                **groups, "SECOND_NATIVE_POSE_ROWS": motors}), chosen["poses"])

        (port / "Cargo.toml").write_text('[package]\nname="demo"\n', encoding="utf-8")
        rule, output, lock = port / models.RULES, port / models.OUTPUT, port / port_modules.LOCK
        rule.write_bytes(raw(before))
        (port / "maps-rules.json").write_bytes(raw({"namespace": "demo", "tags": ["demo:woods"]}))
        git("init", "-q")
        with patch.object(port_modules, "ROOT", root):
            release = port_jar.Release(jar, normalize=False)
            port_modules.initial_modules(port, jar, ["models", "maps"], expected=release.sha256, write=True)
            entry = {"port": str(port), "jar": str(jar)}
            port_modules.refresh([entry], ["models", "maps"], explicit=True, write=True)
            prior_lock = lock.read_bytes()
            old_record = json.loads(prior_lock)
            self.assertEqual(output.read_bytes(), old_rust)
            resource = "resources/assets/demo/moddedmc/multipart_native.json"
            asset = port / resource
            asset_raw = asset.read_bytes()
            self.assertEqual(old_record["modules"]["models"]["resources"],
                             {resource: hashlib.sha256(asset_raw).hexdigest()})
            sibling = port / old_record["modules"]["maps"]["path"]
            sibling_raw = sibling.read_bytes()
            revision = commit("protected old model poses")
            git("update-ref", "refs/remotes/origin/main", revision)
            rule.write_bytes(raw(after))
            commit("reviewed native model pose row selection")
            manifest = self.root / "native-pose-ports.json"
            entries = [{"port": str(port)}]
            manifest.write_bytes(raw(entries))
            for changed, original in ((asset, asset_raw), (sibling, sibling_raw),
                                      (rule, rule.read_bytes())):
                changed.write_bytes(original + b"\n")
                with self.assertRaises(ValueError):
                    port_modules.render_locked_native_pose_rows(entries, revision, write=True)
                self.assertEqual((output.read_bytes(), lock.read_bytes()), (old_rust, prior_lock))
                changed.write_bytes(original)
            argv = ["--render-locked-native-pose-rows", str(manifest), "--prior-commit", revision, "--json"]
            reports = []
            for args, expected_exit in ((argv, 1), ([*argv, "--write"], 0), (argv, 0)):
                with redirect_stdout(io.StringIO()) as report:
                    self.assertEqual(port_batch.main(args), expected_exit)
                reports.append(json.loads(report.getvalue()))
            self.assertEqual(reports[0], reports[1])
            self.assertFalse(reports[1]["fresh_archive_verified"])
            self.assertEqual(reports[2]["ports"][0]["changes"], [])
            self.assertEqual(reports[1]["ports"][0]["changes"], [models.OUTPUT, port_modules.LOCK])
            self.assertEqual(reports[1]["ports"][0]["retained_model_resources"],
                             old_record["modules"]["models"]["resources"])
            self.assertEqual(output.read_bytes(), new_rust)
            self.assertEqual((asset.read_bytes(), sibling.read_bytes()), (asset_raw, sibling_raw))
            updated = json.loads(lock.read_bytes())
            self.assertEqual(updated, {**old_record, "modules": {**old_record["modules"], "models": {
                **old_record["modules"]["models"], "sha256": hashlib.sha256(new_rust).hexdigest(),
                "rules": {models.RULES: hashlib.sha256(rule.read_bytes()).hexdigest()},
            }}})
            self.assertEqual(port_modules.refresh([entry])[0]["changes"], [])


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

    def test_enum_domain_cannot_shadow_emitted_return_types(self):
        jar = self.root / "domain-shadow.jar"
        with zipfile.ZipFile(jar, "w") as z:
            z.writestr("fabric.mod.json", '{"id":"demo"}')
            for block, axis, values in [
                ("option_enum", "option", ("first", "second")),
                ("option_numeric", "option", ("0", "1")),
                ("result_enum", "result", ("first", "second")),
                ("ordinary_enum", "mode", ("first", "second")),
            ]:
                z.writestr(f"assets/demo/blockstates/{block}.json", json.dumps({
                    "variants": {f"{axis}={value}": {"model": "minecraft:block/stone"}
                                 for value in values}}))
            z.writestr("assets/demo/blockstates/local_multipart.json", json.dumps({
                "multipart": [{"apply": {"model": "minecraft:block/stone"}}]}))

        option = {"demo:option_enum": {"states": ["option=first", "option=second"], "domain": "enum"}}
        with self.assertRaisesRegex(ValueError, "Option shadows a generated return type"):
            models.select(jar, option)

        result = {"demo:result_enum": {"states": ["result=first", "result=second"], "domain": "enum"}}
        ordinary = {"demo:ordinary_enum": {"states": ["mode=first", "mode=second"], "domain": "enum"}}
        multipart = {"demo:local_multipart": {"multipart": {
            "axes": {"open": ["false", "true"]}, "local": "minecraft:block/stone"}}}
        with self.assertRaisesRegex(ValueError, "Result shadows a generated return type"):
            models.select(jar, {**result, **multipart})

        # Result is not used by an ordinary model-only module. Numeric
        # option_domain is a nested module, so it also does not shadow Option.
        standalone = models.module(models.select(jar, result))
        self.assertIn(b"pub(crate) enum Result {", standalone)
        self.assertNotIn(b"-> Result<", standalone)
        numeric = {"demo:option_numeric": {"states": ["option=0", "option=1"], "domain": "numeric"}}
        self.assertIn(b"pub(crate) mod option_domain {", models.module(models.select(jar, numeric)))
        mixed = models.module(models.select(jar, {**ordinary, **multipart}))
        self.assertIn(b"pub(crate) enum Mode {", mixed)
        self.assertIn(b"-> Result<(), moddedmc_api::RegistrationError>", mixed)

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


class PartialCollarScope(JavaFixture):
    def test_released_collar_and_attachment_groups_keep_distinct_animation_and_alias_scope(self):
        self.compile_fixture({
            "net/minecraft/resources/ResourceLocation": """public class ResourceLocation {
                public static ResourceLocation fromNamespaceAndPath(String namespace, String path) { return null; }
            }""",
            "dev/engine_room/flywheel/lib/model/baked/PartialModel": """import net.minecraft.resources.ResourceLocation;
                public class PartialModel {
                    public static PartialModel of(ResourceLocation id) { return null; }
                }""",
            "net/createmod/catnip/animation/LerpedFloat": """public class LerpedFloat {
                public enum Chaser { LINEAR }
                public float getValue(float partial) { return 0; }
                public LerpedFloat chase(double target, double speed, Chaser kind) { return this; }
            }""",
            "net/minecraft/world/level/block/state/BlockState": "public class BlockState {}",
            "dev/engine_room/flywheel/lib/transform/Translate": "public interface Translate {}",
            "net/createmod/catnip/render/SuperByteBuffer": """public interface SuperByteBuffer {
                dev.engine_room.flywheel.lib.transform.Translate translate(float x, float y, float z);
            }""",
            "demo/Parts": """import dev.engine_room.flywheel.lib.model.baked.PartialModel;
                import net.minecraft.resources.ResourceLocation;
                public class Parts {
                    public static final PartialModel MIDDLE = block("port/middle");
                    public static final PartialModel MIDDLE_POWERED = block("port/powered");
                    public static final PartialModel TOP = block("port/top");
                    public static final PartialModel MIRROR = block("symmetry/plane");
                    private static PartialModel block(String path) {
                        return PartialModel.of(ResourceLocation.fromNamespaceAndPath("demo", "block/" + path));
                    }
                }""",
            "demo/Controller": """import net.createmod.catnip.animation.LerpedFloat;
                public class Controller {
                    int transferTimer;
                    float distance;
                    LerpedFloat connectionAnimation;
                    Integer getTransferTimeout() { return 40; }
                    public boolean isConnected() {
                        int timeout = getTransferTimeout();
                        return transferTimer >= 6 && transferTimer <= timeout + 6;
                    }
                    public float getExtensionDistance(float partial) {
                        return (float) (Math.pow(connectionAnimation.getValue(partial), 3.0) * distance / 4.0);
                    }
                    public float getConnectionDistance() { return distance; }
                }""",
            "demo/Movement": """import net.createmod.catnip.animation.LerpedFloat;
                public class Movement {
                    static class Context { boolean stall; }
                    static LerpedFloat getAnimation(Context ctx) { return null; }
                    public static void findInterface(LerpedFloat animation, Controller controller) {
                        animation.chase(controller.getConnectionDistance() / 4f, 0.125, LerpedFloat.Chaser.LINEAR);
                    }
                    public static void reset(Context ctx) {
                        ctx.stall = false;
                        getAnimation(ctx).chase(0, 0.125, LerpedFloat.Chaser.LINEAR);
                    }
                }""",
            "demo/Renderer": """import net.minecraft.world.level.block.state.BlockState;
                import net.createmod.catnip.render.SuperByteBuffer;
                public class Renderer {
                    public static void render(BlockState state, boolean powered, float extension, Object a, Object b,
                            SuperByteBuffer middle, SuperByteBuffer top) {
                        middle.translate(0f, extension * 0.625f + 0.25f, 0f);
                        top.translate(0f, extension, 0f);
                    }
                }""",
        })
        jar = self.root / "mixed-parts.jar"
        with zipfile.ZipFile(jar, "w") as archive:
            archive.writestr("fabric.mod.json", '{"id":"demo"}')
            for source in (self.root / "demo").glob("*.class"):
                archive.write(source, source.relative_to(self.root).as_posix())
            archive.writestr("assets/demo/blockstates/port.json", '{"variants":{"":{"model":"demo:block/port/top"}}}')
            for model in ("port/middle", "port/powered", "port/top", "symmetry/plane"):
                archive.writestr(f"assets/demo/models/block/{model}.json", '{"parent":"minecraft:block/block"}')
        digest = hashlib.sha256(jar.read_bytes()).hexdigest()
        groups = {"port": {"mode": "renderer", "fields": {
            "middle": "MIDDLE", "middle_powered": "MIDDLE_POWERED", "top": "TOP"}}}
        collar = {"controller": "demo/Controller", "renderer": "demo/Renderer", "movement": "demo/Movement"}
        legacy = {"namespace": "demo", "owner": "demo/Parts", "groups": groups, "collar": collar}
        old = models.select_partials(jar, legacy, expected=digest)
        self.assertEqual(old["demo:port"]["motion"], dict(ramp=6, exponent=3.0, divisor=4.0,
                                                         step=0.125, scale=0.625, offset=0.25))
        mixed_groups = {**groups, "symmetry": {"mode": "attachments", "fields": {"plane": "MIRROR"}}}
        mixed = {**legacy, "groups": mixed_groups, "collar": {**collar, "groups": ["port"]}}
        chosen = models.select_partials(jar, mixed, expected=digest)
        self.assertEqual(chosen["demo:port"], old["demo:port"])
        self.assertEqual(chosen["demo:symmetry"], {"mode": "attachments", "parts": {"plane": "demo:block/symmetry/plane"}})
        out = models.partial_models_module(chosen)
        self.assertEqual(out.count(b"const MOTION:"), 1)
        self.assertIn(b'"demo:moddedmc/parts/plane"', out)
        existing = json.dumps({"unowned": {"obj": "demo:models/raw.obj"}}).encode()
        before = models.partial_descriptor(existing, old)
        after = models.partial_descriptor(before, chosen)
        self.assertEqual(models.partial_projection(before, models.partial_aliases(old)),
                         models.partial_projection(after, models.partial_aliases(old)))
        self.assertEqual(json.loads(after)["unowned"], json.loads(existing)["unowned"])
        self.assertEqual(json.loads(after)["plane"], "demo:block/symmetry/plane")
        client_groups = {**groups, "symmetry": {"mode": "client_attachments", "fields": {"plane": "MIRROR"}}}
        client_policy = {**mixed, "groups": client_groups}
        client = models.select_partials(jar, client_policy, expected=digest)
        self.assertEqual(client["demo:symmetry"],
                         {"mode": "client_attachments", "parts": {"plane": "demo:block/symmetry/plane"}})
        self.assertEqual(models.partial_models_module(client), models.partial_models_module(old))
        self.assertEqual(models.partial_aliases(client), models.partial_aliases(chosen))
        self.assertEqual(models.partial_descriptor(before, client), after)
        with self.assertRaisesRegex(ValueError, "non-attachment group"):
            models.select_partials(jar, {**client_policy, "collar": {**collar, "groups": ["symmetry"]}}, expected=digest)
        # Legacy policy remains fail-closed for undeclared mixed motion.
        with self.assertRaisesRegex(ValueError, "three portable collar parts"):
            models.select_partials(jar, {**legacy, "groups": mixed_groups}, expected=digest)
        for selected in ([], ["port", "port"], ["unknown"], ["port", 1]):
            with self.subTest(groups=selected), self.assertRaisesRegex(ValueError, "distinct reviewed"):
                models.select_partials(jar, {**mixed, "collar": {**collar, "groups": selected}}, expected=digest)
        with self.assertRaisesRegex(ValueError, "non-attachment group"):
            models.select_partials(jar, {**mixed, "collar": {**collar, "groups": ["symmetry"]}}, expected=digest)



class PinnedDependencyParts(JavaFixture):
    def sources(self, *, shadow=False, missing=False, asset_shadow=False):
        self.compile_fixture({
            "net/minecraft/resources/ResourceLocation": """public class ResourceLocation {
                public static ResourceLocation fromNamespaceAndPath(String ns, String path) { return null; }
            }""",
            "dev/engine_room/flywheel/lib/model/baked/PartialModel": """
                import net.minecraft.resources.ResourceLocation;
                public class PartialModel {
                    public static PartialModel of(ResourceLocation id) { return null; }
                }""",
            "library/Parts": """
                import dev.engine_room.flywheel.lib.model.baked.PartialModel;
                import net.minecraft.resources.ResourceLocation;
                public class Parts {
                    public static final PartialModel ONE = block("flame/one");
                    public static final PartialModel TWO = block("flame/two");
                    public static final PartialModel UNUSED = block("flame/unused");
                    private static PartialModel block(String path) {
                        return PartialModel.of(ResourceLocation.fromNamespaceAndPath("library", "block/" + path));
                    }
                }""",
            "demo/OwnParts": """
                import dev.engine_room.flywheel.lib.model.baked.PartialModel;
                import net.minecraft.resources.ResourceLocation;
                public class OwnParts {
                    public static final PartialModel OWN = block("own/first");
                    private static PartialModel block(String path) {
                        return PartialModel.of(ResourceLocation.fromNamespaceAndPath("demo", "block/" + path));
                    }
                }""",
            "demo/Renderer": """
                import dev.engine_room.flywheel.lib.model.baked.PartialModel;
                public class Renderer {
                    public static PartialModel pick(boolean active) {
                        return active ? library.Parts.ONE : library.Parts.TWO;
                    }
                    public static PartialModel unrelated() { return library.Parts.UNUSED; }
                }""",
        })
        dependency = self.root / "library-exact.jar"
        with zipfile.ZipFile(dependency, "w") as archive:
            archive.writestr("fabric.mod.json", '{"id":"library","version":"1"}')
            archive.write(self.root / "library/Parts.class", "library/Parts.class")
            for name in ("one", "two", "unused"):
                if not (missing and name == "two"):
                    archive.writestr(f"assets/library/models/block/flame/{name}.json", '{}')
        primary = self.root / "primary.jar"
        with zipfile.ZipFile(primary, "w") as archive:
            archive.writestr("fabric.mod.json", '{"id":"demo","version":"1"}')
            for name in ("demo/OwnParts", "demo/Renderer"):
                archive.write(self.root / (name + ".class"), name + ".class")
            if shadow:
                archive.write(self.root / "library/Parts.class", "library/Parts.class")
            if asset_shadow:
                archive.writestr("assets/library/models/block/flame/one.json", '{"parent":"demo:block/other"}')
            archive.writestr("assets/demo/models/block/own/first.json", '{}')
        pin = hashlib.sha256(dependency.read_bytes()).hexdigest()
        digest = hashlib.sha256(primary.read_bytes()).hexdigest()
        dep_rule = dict(file=dependency.name, sha256=pin, namespace="library", owner="library/Parts",
                        consumer="demo/Renderer", methods=[[
                            "pick", "(Z)Ldev/engine_room/flywheel/lib/model/baked/PartialModel;"]])
        policy = dict(namespace="demo", owner="demo/OwnParts", groups={
            "own": dict(mode="attachments", fields={"first": "OWN"}, aliases={"first": "own/first"}),
            "flame": dict(mode="attachments", fields={"one": "ONE", "two": "TWO"},
                          aliases={"one": "burner/one", "two": "burner/two"}, dependency=dep_rule),
            "preview": dict(mode="client_attachments", fields={"client/preview": "OWN"}),
        })
        return primary, dependency, digest, policy

    def test_real_dependency_partial_references_and_nested_existing_aliases(self):
        primary, _, digest, policy = self.sources()
        chosen = models.select_partials(primary, policy, expected=digest)
        expected = {"own/first": "demo:block/own/first", "client/preview": "demo:block/own/first",
                    "burner/one": "library:block/flame/one", "burner/two": "library:block/flame/two"}
        self.assertEqual(models.partial_aliases(chosen), expected)
        generated = models.partial_models_module(chosen)
        self.assertIn(b'const ONE: &str = "demo:moddedmc/parts/burner/one"', generated)
        self.assertIn(b'const TWO: &str = "demo:moddedmc/parts/burner/two"', generated)
        self.assertIn(b'const FIRST: &str = "demo:moddedmc/parts/own/first"', generated)
        self.assertNotIn(b"mod preview", generated)
        descriptor = json.dumps({**expected, "unowned": {"obj": "demo:models/other.obj"}}).encode()
        self.assertEqual(models.partial_descriptor(descriptor, chosen), descriptor)
        self.assertEqual(json.loads(models.partial_projection(descriptor, models.partial_aliases(chosen))), expected)

    def test_real_unselected_dependency_field_wrong_source_shadow_and_aliases_refuse(self):
        primary, dependency, digest, policy = self.sources()
        group = policy["groups"]["flame"]
        group["fields"]["unused"] = "UNUSED"
        group["aliases"]["unused"] = "burner/unused"
        with self.assertRaisesRegex(ValueError, "no actual primary renderer reference"):
            models.select_partials(primary, policy, expected=digest)
        del group["fields"]["unused"]
        del group["aliases"]["unused"]
        group["aliases"]["one"] = "../unsafe"
        with self.assertRaisesRegex(ValueError, "distinct mapped attachment aliases"):
            models.select_partials(primary, policy, expected=digest)
        group["aliases"]["one"] = "burner/two"
        with self.assertRaisesRegex(ValueError, "distinct mapped attachment aliases"):
            models.select_partials(primary, policy, expected=digest)
        group["aliases"]["one"] = "burner/one"
        policy["groups"]["preview"]["fields"]["../unsafe"] = "OWN"
        with self.assertRaisesRegex(ValueError, "invalid display partial field"):
            models.select_partials(primary, policy, expected=digest)
        del policy["groups"]["preview"]["fields"]["../unsafe"]
        old = dependency.read_bytes()
        dependency.write_bytes(old + b" ")
        with self.assertRaisesRegex(ValueError, "dependency release or namespace changed"):
            models.select_partials(primary, policy, expected=digest)
        dependency.write_bytes(old)
        primary, _, digest, policy = self.sources(shadow=True)
        with self.assertRaisesRegex(ValueError, "shadows a selected dependency"):
            models.select_partials(primary, policy, expected=digest)
        primary, _, digest, policy = self.sources(asset_shadow=True)
        with self.assertRaisesRegex(ValueError, "shadows a selected dependency model"):
            models.select_partials(primary, policy, expected=digest)
        primary, _, digest, policy = self.sources(missing=True)
        with self.assertRaisesRegex(ValueError, "no exact shipped model"):
            models.select_partials(primary, policy, expected=digest)


if __name__ == "__main__":
    unittest.main()
