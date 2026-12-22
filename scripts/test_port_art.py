"""Regression cases for staging release art for existing native ports."""

import base64
import hashlib
import importlib.util
import io
import json
import struct
import tempfile
import unittest
import zipfile
import zlib
from pathlib import Path
from unittest.mock import patch

import port_art
import port_art_trial
import port_model_report
import port_rig_art
import port_sign_art

PIXEL = base64.b64decode(
    "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAQAAAC1HAwCAAAAC0lEQVR42mP8/x8AAwMCAO+/aZkAAAAASUVORK5CYII=")


def sign_png(width, height):
    def chunk(kind, raw):
        return struct.pack(">I", len(raw)) + kind + raw + struct.pack(">I", zlib.crc32(kind + raw))

    header = struct.pack(">IIBBBBB", width, height, 8, 0, 0, 0, 0)
    return (PIXEL[:8] + chunk(b"IHDR", header) + chunk(b"IDAT", zlib.compress(bytes((width + 1) * height)))
            + chunk(b"IEND", b""))


class ArtTest(unittest.TestCase):
    def setUp(self):
        self.port = Path(self.enterContext(tempfile.TemporaryDirectory()))
        self.assets = self.port / "resources/assets/demo"
        self.jar = self.port / "release.jar"

    def native(self, name, data):
        path = self.assets / name
        path.parent.mkdir(parents=True, exist_ok=True)
        path.write_text(json.dumps(data))

    def release(self, entries):
        with zipfile.ZipFile(self.jar, "w") as jar:
            for name, value in entries.items():
                jar.writestr(name, value if isinstance(value, bytes) else json.dumps(value))

    def registered(self, *, blocks=None, items=None, special=None, chests=None):
        path = self.port / "native-models.json"
        path.write_text(json.dumps(dict(version=1, packaged_only=True,
                                        pack_sha256=hashlib.sha256(self.jar.read_bytes()).hexdigest(),
                                        blocks=blocks or {}, items=items or {}, special=special or {}, chests=chests or {})))
        return path

    def test_display_obj_traces_release_and_requires_emitted_mesh(self):
        self.native("moddedmc/display_parts.json", {"rotor/body": {
            "obj": "demo:models/block/rotor.obj",
            "textures": {"rotor": "demo:textures/block/rotor.png"}}})
        obj = "assets/demo/models/block/rotor.obj"
        texture = "assets/demo/textures/block/rotor.png"
        item = "assets/demo/items/moddedmc/parts/rotor/body.json"
        mesh = "assets/demo/moddedmc/meshes/moddedmc/parts/rotor/body.json"
        geometry = (b"v 0 0 0\nv 1 0 0\nv 0 1 0\nvt 0 0\nvt 1 0\nvt 0 1\n"
                    b"usemtl rotor\nf 1/1 2/2 3/3\n")
        self.release({obj: geometry, texture: PIXEL})
        report, staged = port_art.stage(self.port, [self.jar])
        self.assertEqual(report["obj_display_parts"], 1)
        self.assertEqual(set(staged), {obj, texture})
        self.release({obj: geometry.replace(b"usemtl rotor", b"usemtl missing"), texture: PIXEL})
        with self.assertRaisesRegex(ValueError, "undeclared OBJ material"):
            port_art.stage(self.port, [self.jar])
        item_json = {"model": {"type": "minecraft:model", "model": "moddedmc:block/empty"}}
        served = {item: item_json, texture: PIXEL}
        self.release(served)
        with self.assertRaisesRegex(ValueError, "missing .*meshes"):
            port_art.stage(self.port, [self.jar], served=True)
        triangle = [[0, 0, 0, 0, 1], [1, 0, 0, 1, 1], [0, 1, 0, 0, 0], [0, 1, 0, 0, 0]]
        layer = {"texture": "demo:textures/block/rotor.png", "quads": [triangle]}
        served[mesh] = {"version": 1, "layers": [layer]}
        self.release(served)
        report, staged = port_art.stage(self.port, [self.jar], served=True)
        self.assertEqual(report["obj_display_parts"], 1)
        self.assertFalse(staged)
        layer["texture"] = "minecraft:textures/block/stone.png"
        self.release(served)
        with self.assertRaisesRegex(ValueError, "substituted OBJ texture"):
            port_art.stage(self.port, [self.jar], served=True)

    def test_obj_item_mesh_keeps_vanilla_fallback_and_exact_release_transforms(self):
        display = {"gui": {"rotation": [30, 225, 0], "scale": [0.45, 0.45, 0.45]},
                   "fixed": {"rotation": [90, 0, 0], "scale": [0.45, 0.45, 0.45]}}
        rows = {"rotor": {"part": "rotor", "source": "demo:block/release_rotor",
                          "fallback": "demo:block/moddedmc/mesh_item/rotor"}}
        fallback = {"parent": "minecraft:block/block", "display": display}
        self.native("models/block/moddedmc/mesh_item/rotor.json", fallback)
        self.native("moddedmc/item_meshes.json", rows)
        self.native("moddedmc/display_parts.json", {"rotor": {
            "obj": "demo:models/block/rotor.obj", "textures": {"rotor": "demo:textures/block/rotor.png"}}})
        obj = "assets/demo/models/block/rotor.obj"
        texture = "assets/demo/textures/block/rotor.png"
        source = "assets/demo/models/block/release_rotor.json"
        wrapper = "assets/demo/models/item/rotor.json"
        mtl = "assets/demo/models/block/rotor.mtl"
        parent = "assets/demo/models/block/rotor_materials.json"
        release = {obj: b"mtllib rotor.mtl\nv 0 0 0\nv 1 0 0\nv 0 1 0\nvt 0 0\nvt 1 0\nvt 0 1\n"
                        b"usemtl rotor\nf 1/1 2/2 3/3\n",
                   texture: PIXEL, wrapper: {"parent": "demo:block/release_rotor"},
                   mtl: b"newmtl rotor\nmap_Kd #rotor\n",
                   parent: {"textures": {"metal": "demo:block/rotor"}},
                   source: {"loader": "neoforge:obj", "model": "demo:models/block/rotor.obj",
                            "flip_v": True, "display": display, "parent": "demo:block/rotor_materials",
                            "textures": {"rotor": "#metal"}}}
        self.release(release)
        report, staged = port_art.stage(self.port, [self.jar])
        self.assertEqual(report["obj_items"], 1)
        self.assertEqual(set(staged), {obj, texture})
        registered = self.registered(items={"demo:rotor": "demo:block/moddedmc/mesh_item/rotor"})
        scoped, _ = port_art.stage(self.port, [self.jar], registered=registered,
                                   select=["demo:rotor"], only_registered=True)
        self.assertEqual(scoped["obj_items"], 1)
        release[parent]["textures"]["metal"] = "demo:block/wrong"
        self.release(release)
        with self.assertRaisesRegex(ValueError, "release OBJ item texture differs"):
            port_art.stage(self.port, [self.jar])
        release[parent]["textures"]["metal"] = "demo:block/rotor"
        release[source]["display"] = {"gui": {"rotation": [30, 45, 0]}}
        self.release(release)
        with self.assertRaisesRegex(ValueError, "source or transforms differ"):
            port_art.stage(self.port, [self.jar])
        triangle = [[0, 0, 0, 0, 1], [1, 0, 0, 1, 1], [0, 1, 0, 0, 0], [0, 1, 0, 0, 0]]
        served = {
            "assets/demo/items/moddedmc/parts/rotor.json":
                {"model": {"type": "minecraft:model", "model": "moddedmc:block/empty"}},
            "assets/demo/items/rotor.json":
                {"model": {"type": "minecraft:model", "model": "demo:block/moddedmc/mesh_item/rotor"}},
            "assets/demo/models/block/moddedmc/mesh_item/rotor.json": fallback,
            "assets/demo/moddedmc/meshes/moddedmc/parts/rotor.json":
                {"version": 1, "layers": [{"texture": "demo:textures/block/rotor.png", "quads": [triangle]}]},
            texture: PIXEL,
        }
        self.release(served)
        report, _ = port_art.stage(self.port, [self.jar], served=True)
        self.assertEqual(report["obj_items"], 1)
        served["assets/demo/items/rotor.json"]["model"]["model"] = "minecraft:block/stone"
        self.release(served)
        with self.assertRaisesRegex(ValueError, "substituted OBJ item fallback"):
            port_art.stage(self.port, [self.jar], served=True)

    def test_targeted_trial_still_requires_each_selected_parent(self):
        self.native("moddedmc/display_parts.json", {"unrelated": "other:missing"})
        self.native("models/unused.json", {"parent": "other:missing"})
        self.native("models/lamp.json", {"parent": "demo:body"})
        self.release({"assets/demo/models/body.json": {"textures": {"all": "demo:lit"}},
                      "assets/demo/textures/lit.png": PIXEL})
        path = self.registered(blocks={"demo:lamp": ["demo:lamp"]})
        args = dict(registered=path, select=["demo:lamp"])
        with self.assertRaisesRegex(ValueError, "missing assets/other/models/missing"):
            port_art.stage(self.port, [self.jar], **args)
        report, files = port_art.stage(self.port, [self.jar], only_registered=True, **args)
        self.assertEqual(report["ready"], ["demo:lamp"])
        self.assertEqual(set(files), {"assets/demo/models/body.json", "assets/demo/textures/lit.png"})
        self.release({})
        with self.assertRaisesRegex(ValueError, "missing assets/demo/models/body"):
            port_art.stage(self.port, [self.jar], only_registered=True, **args)

    def test_report_selects_only_matching_registrations_and_exact_served_archive(self):
        self.release({"assets/demo/items/red.json": {
            "model": {"type": "minecraft:model", "model": "minecraft:item/red_dye"}}})
        ids = {"demo:red": "minecraft:item/red_dye", "other:red": "other:item/red"}
        path = self.registered(items=ids)
        report, files = port_art.stage(self.port, [self.jar], registered=path, select=["demo:r*", "demo:red"],
                                       served=True)
        self.assertEqual(report["ready"], ["demo:red"])
        self.assertEqual(report["vanilla"], ["demo:red"])
        self.assertFalse(files)
        for pattern in ("demo:absent*", "*:red", "demo:../red", "demo:[r]*"):
            with self.subTest(pattern=pattern), self.assertRaises(ValueError):
                port_model_report.selection(path, [pattern])
        self.release({})
        with self.assertRaisesRegex(ValueError, "different server pack"):
            port_art.stage(self.port, [self.jar], registered=path, select=["demo:*"], served=True)
        for key in ("demo:../escape", "demo:a//b", "demo:drive:x", "demo:CON"):
            with self.subTest(key=key), self.assertRaisesRegex(ValueError, "invalid native model registration"):
                port_model_report.selection(self.registered(items={key: "demo:ok"}), ["demo:*"])

    def test_client_index_distinguishes_item_definitions_from_models_and_checks_implicit_sprites(self):
        client = self.port / "client.jar"
        with zipfile.ZipFile(client, "w") as archive:
            archive.writestr("version.json", '{"id":"26.3"}')
            archive.writestr("assets/minecraft/items/white_banner.json", "{}")
            archive.writestr("assets/minecraft/models/item/generated.json", '{"parent":"builtin/generated"}')
            archive.writestr("assets/minecraft/models/item/oak_boat.json", "{}")
            archive.writestr("assets/minecraft/textures/item/paper.png", PIXEL)
            for frame in range(32):
                archive.writestr(f"assets/minecraft/models/item/compass_{frame:02}.json", "{}")
        self.release({
            "assets/demo/models/item/sail.json": {"parent": "item/generated", "textures": {"layer0": "item/paper"}},
            "assets/demo/models/item/bad.json": {"textures": {"particle": "item/missing"}},
            "assets/demo/models/item/old.json": {"parent": "minecraft:item/white_banner"},
        })
        path = self.registered(items={"demo:banner": "minecraft:item/white_banner", "demo:sail": "demo:item/sail",
                                     "demo:boat": "minecraft:item/oak_boat", "demo:bad": "demo:item/bad",
                                     "demo:old": "demo:item/old", "demo:locator": "minecraft:item/compass"})
        report, files = port_art.stage(self.port, [self.jar], registered=path, select=["demo:*"], available=True,
                                       client=port_art.ClientAssets(client))
        self.assertEqual(report["client"]["sha256"], hashlib.sha256(client.read_bytes()).hexdigest())
        self.assertEqual(report["ready"], ["demo:boat", "demo:locator", "demo:sail"])
        self.assertIn("models/item/white_banner.json", report["review"]["demo:banner"])
        self.assertIn("models/item/white_banner.json", report["review"]["demo:old"])
        self.assertIn("textures/item/missing.png", report["review"]["demo:bad"])
        self.assertEqual(list(files), ["assets/demo/models/item/sail.json"])
        with self.assertRaisesRegex(ValueError, "expected a Minecraft client"):
            port_art.ClientAssets(self.jar)

    def test_legacy_rig_assets_are_migrated_and_served_clip_is_checked(self):
        descriptor = "assets/demo/moddedmc/rigs/otter.json"
        rig = dict(geometry="demo:entity/otter", animations="demo:otter", clip="",
                   texture="demo:textures/otter.png", textures={"wet": "demo:textures/wet.png"})
        package = self.port / "demo.mmc"
        with zipfile.ZipFile(package, "w") as archive:
            archive.writestr(descriptor, json.dumps(rig))
        self.release({"assets/demo/geo/entity/otter.geo.json": {"minecraft:geometry": [{"bones": [{"name": "body"}]}]},
                      "assets/demo/animations/otter.animation.json": {"animations": {"": {"loop": True}}},
                      "assets/demo/textures/otter.png": PIXEL, "assets/demo/textures/wet.png": PIXEL})

        def inspect(served=False):
            report = self.registered(items={"demo:otter": "minecraft:item/paper"})
            return port_art.stage(self.port, [self.jar], registered=report, select=["demo:otter"],
                                  packaged=package, served=served, available=True)

        report, files = inspect()
        self.assertEqual(report["rigs"], {"demo:otter": ["demo:otter"]})
        self.assertFalse(report["vanilla"])
        geometry = "assets/demo/geckolib/models/entity/otter.geo.json"
        animations = "assets/demo/geckolib/animations/otter.animation.json"
        self.assertEqual(set(files), {geometry, animations, "assets/demo/textures/otter.png", "assets/demo/textures/wet.png"})
        self.assertEqual(port_art_trial.extend(package, files), files)
        with self.assertRaisesRegex(ValueError, "unexpected staged path"):
            port_art_trial.extend(package, {"assets/demo/geckolib/models/change.json": b"{}"})
        served = files | {descriptor: rig, "assets/demo/items/otter.json": {
            "model": {"type": "minecraft:model", "model": "minecraft:item/paper"}}}
        self.release(served)
        self.assertEqual(inspect(True)[0]["ready"], ["demo:otter"])
        for bad, reason in (({animations: {"animations": {"swim": {}}}}, "missing default clip"),
                            ({geometry: {"minecraft:geometry": []}}, "model with bones"),
                            ({descriptor: dict(rig, clip="swim")}, "substituted rig"),
                            ({"assets/demo/textures/wet.png": b"bad"}, "invalid PNG")):
            self.release(served | bad)
            report, staged = inspect(True)
            self.assertIn(reason, report["review"]["demo:otter"])
            self.assertFalse(report["rigs"] or report["ready"] or staged)

    def test_equipment_layer_textures_are_required_in_the_served_pack(self):
        descriptor = "assets/demo/moddedmc/rigs/otter.json"
        saddle = "assets/gear/textures/otter/saddle.png"
        chest = "assets/gear/textures/otter/chest.png"
        rig = {"geometry": "demo:otter", "animations": "demo:otter", "clip": "idle",
               "texture": "demo:textures/base.png"}
        package = self.port / "demo.mmc"
        files = {"assets/demo/geckolib/models/otter.geo.json":
                 {"minecraft:geometry": [{"bones": [{"name": "body"}]}]},
                 "assets/demo/geckolib/animations/otter.animation.json": {"animations": {"idle": {}}},
                 "assets/demo/textures/base.png": PIXEL,
                 "assets/demo/items/otter.json": {"model": {"type": "minecraft:model", "model": "minecraft:item/paper"}},
                 saddle: PIXEL, chest: PIXEL}
        layers = ["gear:textures/otter/saddle.png", "gear:textures/otter/chest.png",
                  "textures/entity/boat/oak.png", "gear:textures/otter/saddle.png"]

        def inspect(value, assets, client=None):
            definition = dict(rig, equipment_layers=value)
            # The actual native package has both layers even when the server omitted one.
            with zipfile.ZipFile(package, "w") as archive:
                archive.writestr(descriptor, json.dumps(definition))
                archive.writestr(saddle, PIXEL)
                archive.writestr(chest, PIXEL)
            self.release(assets | {descriptor: definition})
            report = self.registered(items={"demo:otter": "minecraft:item/paper"})
            return port_art.stage(self.port, [self.jar], registered=report, select=["demo:otter"],
                                  packaged=package, served=True, available=True, client=client)[0]

        self.assertEqual(inspect(layers, files)["ready"], ["demo:otter"])
        client_path = self.port / "reference-client.jar"
        with zipfile.ZipFile(client_path, "w") as archive:
            archive.writestr("version.json", '{"id":"26.3"}')
            archive.writestr("assets/minecraft/models/item/generated.json", "{}")
            archive.writestr("assets/minecraft/models/item/paper.json", "{}")
            archive.writestr("assets/minecraft/items/paper.json", "{}")
        client = port_art.ClientAssets(client_path)
        self.assertIn("missing stock texture assets/minecraft/textures/entity/boat/oak.png",
                      inspect(layers, files, client)["review"]["demo:otter"])
        with zipfile.ZipFile(client_path, "a") as archive:
            archive.writestr("assets/minecraft/textures/entity/boat/oak.png", PIXEL)
        self.assertEqual(inspect(layers, files, port_art.ClientAssets(client_path))["ready"], ["demo:otter"])
        for value, served, reason in (
                (layers, {k: v for k, v in files.items() if k != saddle}, saddle),
                (layers, {k: v for k, v in files.items() if k != chest}
                 | {"assets/other/textures/otter/chest.png": PIXEL}, chest),
                (layers, files | {chest: b"bad"}, "invalid PNG"),
                ("gear:textures/otter/chest.png", files, "invalid rig equipment"),
                ([None], files, "invalid rig texture"),
                (["textures/../saddle.png"], files, "invalid rig texture"),
                (["gear:models/item/otter.json"], files, "invalid rig texture")):
            with self.subTest(value=value, reason=reason):
                report = inspect(value, served)
                self.assertFalse(report["ready"] or report["rigs"])
                self.assertIn(reason, report["review"]["demo:otter"])

    def test_block_rig_states_generate_bounded_frame_checks(self):
        keys = [f"demo:moddedmc/display/roost/{i}" for i in range(33)]
        catalog = port_rig_art.descriptors(f"assets/demo/moddedmc/rigs/{k.split(':')[1]}.json" for k in keys)
        self.assertEqual([k for k, _ in catalog["demo:roost"]], sorted(keys))
        cases = port_rig_art.clients(self.port, keys + keys)
        self.assertEqual(list(map(len, cases.values())), [32, 1])
        for case, selected in cases.items():
            text = (self.port / case).read_text()
            checks = [json.loads(line.split(" ", 2)[2]) for line in text.splitlines()
                      if line.startswith("client assert_item_displays ")]
            self.assertEqual([row["model"] for row in checks if row["rig"] and row["count"] == 1], selected)
            self.assertEqual(text.count("cmd summon "), len(selected))
        with self.assertRaisesRegex(ValueError, "invalid rig model"):
            port_rig_art.clients(self.port, ["demo:a\nstop"])

    def test_previous_verified_displays_survive_an_upgrade(self):
        path = self.port / "results.json"
        rig = "demo:moddedmc/display/roost/1"
        verified = ["demo:roost", "demo:egg", "demo:nest"]
        old = dict(verified=verified, vanilla_only=[], after=dict(rigs={"demo:roost": [rig]}))
        path.write_text(json.dumps({"releases": {"demo": old}}))
        _, required = port_art_trial.baseline(path)
        self.assertFalse(port_art_trial.regressions(required, {"demo": old}))
        # A newly registered item offsets the lost one in a simple count.
        new = dict(verified=["demo:roost", "demo:egg", "demo:chick"], vanilla_only=["demo:egg"],
                   after=dict(rigs={"demo:roost": ["demo:moddedmc/display/roost/0"]}))
        self.assertEqual(port_art_trial.regressions(required, {"demo": new}), {"demo": {
            "demo:roost": f"missing rigs: {rig}", "demo:egg": "now stock only", "demo:nest": "no longer verified"}})
        for invalid in ({}, {"releases": {"demo": dict(old, verified="demo:roost")}},
                        {"releases": {"demo": dict(old, verified=[])}}):
            path.write_text(json.dumps(invalid))
            with self.assertRaises(ValueError):
                port_art_trial.baseline(path)

    def test_unavailable_shared_parent_rolls_back_each_failed_tree(self):
        self.release({"assets/demo/models/item/a.json": {"parent": "demo:missing"},
                      "assets/demo/models/item/b.json": {"parent": "demo:missing"},
                      "assets/demo/models/missing.json": {"textures": {"particle": "demo:missing"}},
                      "assets/demo/models/item/c.json": {"parent": "demo:kept"},
                      "assets/demo/models/kept.json": {"parent": "minecraft:item/generated"}})
        path = self.registered(items={f"demo:{k}": f"demo:item/{k}" for k in "abc"})
        with self.assertRaisesRegex(ValueError, "missing .*missing.png"):
            port_art.stage(self.port, [self.jar], registered=path, select=["demo:*"])
        report, files = port_art.stage(self.port, [self.jar], registered=path, select=["demo:*"], available=True)
        self.assertEqual(report["ready"], ["demo:c"])
        self.assertEqual(set(report["review"]), {"demo:a", "demo:b"})
        self.assertEqual(set(files), {"assets/demo/models/item/c.json", "assets/demo/models/kept.json"})

    def test_trial_follows_packaged_parents_and_refuses_changes_outside_art(self):
        package = self.port / "demo.mmc"
        name = "assets/demo/models/item/test.json"
        original = b'{"textures":{"particle":"demo:chosen"}}'
        with zipfile.ZipFile(package, "w") as archive:
            archive.writestr(name, original)
            archive.writestr("native.dll", b"unchanged")
        self.release({name: {"parent": "demo:not_packaged"}, "assets/demo/textures/chosen.png": PIXEL})
        path = self.registered(items={"demo:test": "demo:item/test"})
        _, files = port_art.stage(self.port, [self.jar], registered=path, select=["demo:*"], packaged=package)
        self.assertEqual(files, {"assets/demo/textures/chosen.png": PIXEL})
        before = package.read_bytes()
        for bad in (name, "native.dll", "assets/demo/../other.json", "assets/demo/textures/code.json",
                    "assets/demo/moddedmc/item_definitions/a.json", "assets/demo/models/extra.png"):
            with self.subTest(bad=bad), self.assertRaises(ValueError):
                port_art_trial.extend(package, files | {bad: b"new"})
            self.assertEqual(package.read_bytes(), before)
        self.assertEqual(port_art_trial.extend(package, files), files)
        self.assertFalse(port_art_trial.extend(package, files))
        with zipfile.ZipFile(package) as archive:
            self.assertEqual(archive.read(name), original)
            self.assertEqual(archive.read("native.dll"), b"unchanged")

    def test_multipart_checks_source_arms_and_refuses_substituted_geometry(self):
        block = "demo:hedge"
        base = "assets/demo/models/block/post.json"
        model = {"parent": "minecraft:block/cube_all"}
        self.release({base: model, "assets/demo/blockstates/hedge.json": {"multipart": [
            {"apply": {"model": "demo:block/post"}}, {"apply": {"model": "demo:block/arm", "y": 90}}]}})
        path = self.registered(blocks={block: ["demo:block/post"]}, special={block: "multipart"})
        with self.assertRaisesRegex(ValueError, "missing .*arm.json"):
            port_art.stage(self.port, [self.jar], registered=path, select=[block])
        for parts, reason in (([], "empty composite"), (["demo:moddedmc/multipart/hedge_other/0"], "geometry"),
                              (["demo:moddedmc/multipart/hedge/0", "moddedmc:block/placeholder"], "placeholder")):
            self.release({base: model, "assets/demo/items/moddedmc/multipart/hedge.json": {"model": {
                "type": "minecraft:composite", "models": [{"type": "minecraft:model", "model": p} for p in parts]}}})
            path = self.registered(blocks={block: ["demo:block/post"]}, special={block: "multipart"})
            with self.subTest(parts=parts), self.assertRaisesRegex(ValueError, reason):
                port_art.stage(self.port, [self.jar], registered=path, select=[block], served=True)

    def test_quark_framed_pane_rejects_swapped_connection_masks(self):
        key = "quark:framed_glass_pane"
        prefix = "moddedmc/pane/framed_glass_pane"
        body = {"parent": "minecraft:block/cube_all"}
        package = self.port / "quark.mmc"
        conditions = ({}, {"north": "true"}, {"east": True, "south": "false"}, {"west": False})
        with zipfile.ZipFile(package, "w") as archive:
            archive.writestr("assets/quark/blockstates/framed_glass_pane.json", json.dumps({"multipart": [
                {"when": when, "apply": {"model": f"quark:block/part_{index}"}}
                for index, when in enumerate(conditions)]}))
        entries = {"assets/quark/models/block/framed_glass_pane.json": body}
        for index in range(len(conditions)):
            entries[f"assets/quark/models/{prefix}/part_{index}.json"] = body

        def variant(mask):
            north, east, south, west = (bool(mask & (1 << i)) for i in range(4))
            parts = [0] + ([1] if north else []) + ([2] if east and not south else []) + ([] if west else [3])
            return {"model": {"type": "minecraft:composite", "models": [
                {"type": "minecraft:model", "model": f"quark:{prefix}/part_{part}"} for part in parts]}}

        variants = [f"assets/quark/items/{prefix}/{mask}.json" for mask in range(16)]
        entries.update({name: variant(mask) for mask, name in enumerate(variants)})

        def capture():
            self.release(entries)
            return self.registered(blocks={key: ["quark:block/framed_glass_pane"]}, special={key: "pane"})

        report = capture()
        checked, files = port_art.stage(self.port, [self.jar], registered=report, select=[key],
                                        served=True, packaged=package, available=True)
        self.assertEqual(checked["ready"], [key])
        self.assertEqual(files, {})

        # The flattened ID list still matches, but the client may hide this leaf.
        layer = entries[variants[1]]["model"]["models"]
        leaf = layer[1]
        layer[1] = {"type": "minecraft:condition", "property": "minecraft:using_item",
                    "on_true": leaf, "on_false": {"type": "minecraft:empty"}}
        report = capture()
        with self.assertRaisesRegex(ValueError, "substituted pane parts for mask 1"):
            port_art.stage(self.port, [self.jar], registered=report, select=[key], served=True, packaged=package)
        entries[variants[1]] = variant(1)

        # Every file still points to a real model for the same block. Ordinary path
        # and completeness checks cannot tell that north and east were swapped.
        entries[variants[1]], entries[variants[2]] = entries[variants[2]], entries[variants[1]]
        report = capture()
        with self.assertRaisesRegex(ValueError, "substituted pane parts for mask 1"):
            port_art.stage(self.port, [self.jar], registered=report, select=[key], served=True, packaged=package)

        # No trusted source blockstate means no new projection claim. The legacy
        # shape-only audit stays available for mods whose variants are JAR-only.
        unchecked, _ = port_art.stage(self.port, [self.jar], registered=report, select=[key],
                                      served=True, available=True)
        self.assertEqual(unchecked["ready"], [key])

    def test_native_item_does_not_accept_a_substitute_even_for_stock_models(self):
        for model in ("minecraft:item/stone", "moddedmc:block/placeholder"):
            self.release({"assets/demo/items/test.json": {"model": {"type": "minecraft:model", "model": model}}})
            path = self.registered(items={"demo:test": "minecraft:item/apple"})
            with self.assertRaisesRegex(ValueError, "substituted|placeholder"):
                port_art.stage(self.port, [self.jar], registered=path, select=["demo:*"], served=True)

    def test_comparison_manifest_is_refused_before_staging(self):
        with self.assertRaisesRegex(ValueError, "omit against"):
            port_art_trial.verify([{"against": "old.jar"}], None)

    def test_sign_observation_is_bound_to_placement_and_conflicting_styling_is_rejected(self):
        key = "demo:blue"
        placements = port_sign_art.placements([key])
        log = self.port / "run.log"
        style = dict(id=key, pos=placements[key], sprite="demo:block/blue", editor="demo:textures/gui/blue.png",
                     text_brightness=0.6)
        line = "14:03:01 INFO " + port_sign_art.PREFIX
        log.write_text(line + json.dumps(style | {"pos": [1, 2, 3]}) + "\n")
        self.assertFalse(port_sign_art.observe(log, placements))
        log.write_text(line + json.dumps(style) + "\n")
        self.assertEqual(port_sign_art.observe(log, placements), {key: style})
        with log.open("a") as output:
            output.write(line + json.dumps(style | {"sprite": "demo:block/red"}) + "\n")
        with self.assertRaisesRegex(ValueError, "conflicting sign observations"):
            port_sign_art.observe(log, placements)
        with self.assertRaisesRegex(ValueError, "registered signs"):
            port_sign_art.placements(["demo:blue\nstop"])

    def test_dynamic_sign_needs_the_declared_sprite_and_editor_after_aliasing(self):
        key = "demo:sign"
        self.native("moddedmc/local_client_assets.json", {
            "texture_aliases": {"textures/block/board.png": "textures/entity/wood.png"}})
        raw = "assets/demo/textures/entity/wood.png"
        alias = "assets/demo/textures/block/board.png"
        editor = "assets/demo/textures/gui/board.png"
        signs = {key: dict(sprite="demo:block/board", editor="demo:textures/gui/board.png", text_brightness=0.4)}
        board, gui = sign_png(32, 32), sign_png(24, 26)

        def check(files, *, seen=signs, served=False):
            self.release(files)
            report = self.registered(blocks={key: []}, special={key: "sign"})
            return port_art.stage(self.port, [self.jar], registered=report, select=[key], signs=seen, served=served)

        with self.assertRaisesRegex(ValueError, "no sign appearance"):
            check({raw: board, editor: gui}, seen={})
        self.assertEqual(set(check({raw: board, editor: gui})[1]), {raw, editor})
        with self.assertRaisesRegex(ValueError, "missing .*block/board.png"):
            check({raw: board, editor: gui}, served=True)
        with self.assertRaisesRegex(ValueError, "missing .*gui/board.png"):
            check({alias: board}, served=True)
        self.assertEqual(check({alias: board, editor: gui}, served=True)[0]["ready"], [key])
        with self.assertRaisesRegex(ValueError, "invalid sign appearance"):
            check({}, seen={key: signs[key] | {"text_brightness": True}})

    def test_legacy_sign_sheet_is_staged_once_but_cannot_be_served_as_the_sprite_or_editor(self):
        self.native("moddedmc/local_client_assets.json", {"legacy_signs": ["yew"]})
        key = "demo:yew_sign"
        signs = {key: dict(sprite="demo:block/sign/standing/yew", editor="demo:textures/gui/signs/yew.png",
                           text_brightness=0.4)}
        raw = "assets/demo/textures/entity/signs/yew.png"
        sprite = "assets/demo/textures/block/sign/standing/yew.png"
        gui = "assets/demo/textures/gui/signs/yew.png"

        def check(files, served=True):
            self.release(files)
            report = self.registered(blocks={key: []}, special={key: "sign"})
            return port_art.stage(self.port, [self.jar], registered=report, select=[key], signs=signs, served=served)

        sheet = sign_png(64, 32)
        self.assertEqual(check({raw: sheet}, False)[1], {raw: sheet})
        for board, editor in [(sheet, sign_png(24, 26)), (sign_png(32, 32), sheet)]:
            with self.assertRaisesRegex(ValueError, "wrong sign layout"):
                check({sprite: board, gui: editor})
        self.assertEqual(check({sprite: sign_png(64, 64), gui: sign_png(48, 52)})[0]["ready"], [key])

    def test_sign_clients_choose_editors_from_registered_entities_and_keep_scenes_bounded(self):
        kinds = {"demo:blue": "hanging_sign", "demo:green": "hanging_sign", "demo:name": "sign"}
        kinds.update({f"wood{i}:oak": "sign" for i in range(7)})
        clients = port_sign_art.clients(self.port, kinds, set(kinds))
        self.assertEqual([len(values) for values in clients.values()], [8, 1])
        first = (self.port / "client-signs-1.txt").read_text()
        self.assertIn("with demo:blue", first)
        self.assertNotIn("demo:green", first)
        self.assertEqual(first.count(".HangingSignEditScreen"), 1)
        self.assertEqual(first.count(".SignEditScreen"), 7)
        self.assertIn("execute if block -7 152 0 demo:blue", first)
        self.assertIn("execute if block -5 150 0 demo:name", first)

    def test_packaged_override_is_the_expectation_but_never_a_served_asset(self):
        package = self.port / "demo.mmc"
        item = {"model": {"type": "minecraft:model", "model": "demo:item/egg",
                          "tints": [{"type": "minecraft:constant", "value": 27}]}}
        model = "assets/demo/models/item/egg.json"
        name = "assets/demo/items/egg.json"
        with zipfile.ZipFile(package, "w") as archive:
            archive.writestr("assets/demo/moddedmc/item_definitions/egg.json", json.dumps(item))
            archive.writestr(model, b'{"parent":"minecraft:item/generated"}')

        def check(entries):
            self.release(entries)
            report = self.registered(items={"demo:egg": "minecraft:item/pig_spawn_egg"})
            return port_art.stage(self.port, [self.jar], registered=report, select=["demo:egg"],
                                  packaged=package, served=True)[0]

        with self.assertRaisesRegex(ValueError, "missing .*egg.json"):
            check({name: item})
        with self.assertRaisesRegex(ValueError, "substituted item definition"):
            check({name: {"model": item["model"] | {"tints": []}}})
        result = check({name: item, model: {"parent": "minecraft:item/generated"}})
        self.assertEqual(result["ready"], ["demo:egg"])
        self.assertFalse(result["vanilla"])

    def test_chest_needs_both_halves_in_the_pack_and_every_state_in_the_catalog(self):
        sprites = ["demo:wood/" + side for side in ("single", "left", "right")]
        self.native("moddedmc/chests/oak.json", sprites)
        textures = {f"assets/demo/textures/{s.split(':')[1]}.png": PIXEL for s in sprites}
        self.release(textures)

        def check(served=False):
            report = self.registered(blocks={"demo:oak": ["minecraft:block/chest"]},
                                     items={"demo:oak": "minecraft:item/chest"}, chests={"demo:oak": [41, 42]})
            return port_art.stage(self.port, [self.jar], registered=report, select=["demo:oak"], served=served)

        self.assertEqual(check()[1], textures)
        catalog = "assets/moddedmc/moddedmc/chest_materials.json"
        pack = {k.replace("textures/", "textures/entity/chest/"): v for k, v in textures.items()}
        pack["assets/demo/items/oak.json"] = {"model": {
            "type": "minecraft:special", "base": "minecraft:item/chest",
            "model": {"type": "minecraft:chest", "texture": sprites[0]}}}
        self.release(pack | {catalog: {"41": sprites}})
        with self.assertRaisesRegex(ValueError, "substituted chest materials"):
            check(True)
        pack[catalog] = {"41": sprites, "42": sprites}
        self.release(pack)
        self.assertEqual(check(True)[0]["ready"], ["demo:oak"])
        del pack["assets/demo/textures/entity/chest/wood/right.png"]
        self.release(pack)
        with self.assertRaisesRegex(ValueError, "missing .*right.png"):
            check(True)

    def test_only_missing_dependencies_of_local_models_and_all_branches_are_staged(self):
        def model(value):
            return {"type": "minecraft:model", "model": value, "tints": [{"type": "minecraft:dye"}]}

        self.native("moddedmc/display_parts.json", {
            "animated": {"model": {"type": "minecraft:select",
                                   "cases": [{"when": "holiday", "model": model("demo:special")}],
                                   "fallback": model("demo:base")}},
            "fixed": "demo:static",
        })
        self.native("moddedmc/item_definitions/switch.json", {
            "model": {"type": "minecraft:condition", "on_true": model("demo:glowing"),
                      "on_false": {"type": "minecraft:empty"}}})
        self.native("models/base.json", {"textures": {"particle": "#layer", "layer": "common:item/dot"}})
        self.native("models/item/other.json", {"parent": "demo:other"})
        required = {
            "assets/demo/models/special.json": {"parent": "demo:base"},
            "assets/demo/models/other.json": {"parent": "minecraft:item/generated"},
            "assets/demo/models/static.json": {"parent": "demo:special"},
            "assets/demo/models/glowing.json": {"parent": "item/generated"},
            "assets/common/textures/item/dot.png": PIXEL,
            "assets/common/textures/item/dot.png.mcmeta": {"animation": {}},
        }
        self.release(required | {"assets/demo/models/base.json": {"parent": "demo:wrong"},
                                 "unused.class": b"code", "assets/demo/textures/unrelated.png": PIXEL})
        report, staged = port_art.stage(self.port, [self.jar])
        self.assertEqual(staged.keys(), required.keys())
        self.assertEqual(report["display_parts"], 2)
        first, second = self.port / "a.zip", self.port / "b.zip"
        port_art.write_pack(first, staged)
        port_art.write_pack(second, dict(reversed(staged.items())))
        self.assertEqual(first.read_bytes(), second.read_bytes())
        with self.assertRaises(FileExistsError):
            port_art.write_pack(first, {})

    def test_item_context_checks_host_shape_and_does_not_silently_use_icon(self):
        icon = {"type": "minecraft:model", "model": "demo:item/icon"}
        worn = {"type": "minecraft:model", "model": "demo:block/head"}
        valid = {
            "type": "minecraft:select",
            "property": "minecraft:display_context",
            "cases": [{"when": ["head", "fixed"], "model": worn}],
            "fallback": icon,
        }
        self.assertEqual(list(port_art.model_ids(valid)), ["demo:block/head", "demo:item/icon"])
        for invalid in (
            {key: value for key, value in valid.items() if key != "fallback"},
            valid | {"extra": 0},
            valid | {"cases": []},
            valid | {"cases": [{"when": "HEAD", "model": worn}]},
            valid | {"cases": [{"when": ["head", "head"], "model": worn}]},
            valid | {"cases": [{"when": "head", "model": worn}, {"when": "head", "model": icon}]},
            valid | {"cases": [{"when": ["head", None], "model": worn}]},
            valid | {"cases": [{"when": "gui", "model": icon, "extra": 0}]},
        ):
            with self.subTest(invalid=invalid), self.assertRaisesRegex(ValueError, "display_context"):
                list(port_art.model_ids(invalid))

    def test_gui_and_atlas_roots_use_native_paths_and_sprite_references(self):
        self.native("moddedmc/screens.json", {"table": {"texture": "textures/gui/background.png",
                    "atlases": {"buttons": {"texture": "textures/gui/shared.png"}}}})
        self.native("moddedmc/local_client_assets.json", {"textures": ["textures/gui/shared.png", "textures/item/no.png"]})
        self.native("models/block/cabinet.json", {"textures": {"glass": {"sprite": "demo:block/clear", "force_translucent": True}}})
        files = {"assets/demo/textures/" + p + ".png": PIXEL for p in ("gui/background", "gui/shared", "block/clear")}
        self.release(files)
        report, staged = port_art.stage(self.port, [self.jar], screens=True)
        self.assertEqual(report["screen_textures"], 2)
        self.assertEqual(staged, files)
        self.release({"assets/demo/textures/gui/shared.png": PIXEL})
        with self.assertRaisesRegex(ValueError, "missing .*background.png"):
            port_art.stage(self.port, [self.jar], screens=True, served=True)
        self.native("moddedmc/screens.json", {"table": {"texture": "textures/gui/../stray.png"}})
        with self.assertRaisesRegex(ValueError, "invalid screen texture"):
            port_art.stage(self.port, [self.jar], screens=True)

    def test_virtual_fluid_sprite_catalog_traces_release_and_served_atlas(self):
        self.native("moddedmc/fluid_sprites.json", ["demo:fluid/honey", "demo:block/water"])
        raw = "assets/demo/textures/fluid/honey.png"
        atlas = "assets/demo/textures/block/moddedmc/fluid/fluid/honey.png"
        unchanged = "assets/demo/textures/block/water.png"
        animation = {"animation": {"frametime": 2}}
        self.release({raw: PIXEL, raw + ".mcmeta": animation, unchanged: PIXEL})
        _, staged = port_art.stage(self.port, [self.jar])
        self.assertEqual(set(staged), {raw, raw + ".mcmeta", unchanged})
        with self.assertRaisesRegex(ValueError, "missing .*block/moddedmc/fluid"):
            port_art.stage(self.port, [self.jar], served=True)
        self.release({atlas: PIXEL, atlas + ".mcmeta": animation, unchanged: PIXEL})
        report, _ = port_art.stage(self.port, [self.jar], served=True)
        self.assertEqual(report["virtual_fluid_sprites"], 2)
        self.native("moddedmc/fluid_sprites.json", ["other:fluid/honey"])
        with self.assertRaisesRegex(ValueError, "fluid sprite"):
            port_art.stage(self.port, [self.jar])

    def test_tile_composition_is_private_and_cannot_overwrite_or_escape(self):
        self.native("moddedmc/local_client_assets.json", {"textures": ["textures/gui/full.png"]})
        target = "assets/demo/textures/gui/full.png"
        source = "assets/demo/textures/gui/part.png"
        recipe = {target: {"size": [2, 2], "layers": [
            {"source": "textures/gui/part.png", "at": [1, 0], "size": [1, 1], "rows": 2}]}}
        rules = self.port / "screen-art.json"
        rules.write_text(json.dumps(recipe))
        self.release({target: PIXEL, source: PIXEL})
        with self.assertRaisesRegex(ValueError, "refusing to replace"):
            port_art.stage(self.port, [self.jar], screens=True)
        self.release({source: PIXEL})
        if not importlib.util.find_spec("PIL"):
            with self.assertRaisesRegex(ValueError, "Pillow"):
                port_art.stage(self.port, [self.jar], screens=True)
            return
        from PIL import Image
        _, staged = port_art.stage(self.port, [self.jar], screens=True)
        self.assertEqual(set(staged), {target})
        with Image.open(io.BytesIO(staged[target])) as canvas:
            self.assertEqual(canvas.getchannel("A").tobytes(), bytes([0, 255, 0, 255]))
        recipe[target]["layers"][0]["rows"] = 3
        rules.write_text(json.dumps(recipe))
        with self.assertRaisesRegex(ValueError, "outside canvas"):
            port_art.stage(self.port, [self.jar], screens=True)

    def test_served_check_rejects_placeholders_and_never_fills_from_local_art(self):
        self.native("moddedmc/display_parts.json", {"head": "demo:head"})
        self.native("models/head.json", {"textures": {"particle": "demo:dot"}})
        part = "assets/demo/items/moddedmc/parts/head.json"
        head = "assets/demo/models/head.json"
        descriptor = {"model": {"type": "minecraft:model", "model": "demo:head"}}
        self.release({part: {"model": {"type": "minecraft:model", "model": "moddedmc:block/placeholder"}}})
        with self.assertRaisesRegex(ValueError, "server substituted model"):
            port_art.stage(self.port, [self.jar], served=True)
        self.release({part: descriptor})
        with self.assertRaisesRegex(ValueError, "missing assets/demo/models/head.json"):
            port_art.stage(self.port, [self.jar], served=True)
        self.release({part: descriptor, head: {"textures": {"particle": "moddedmc:block/placeholder"}}})
        with self.assertRaisesRegex(ValueError, "placeholder in"):
            port_art.stage(self.port, [self.jar], served=True)
        self.release({part: descriptor, head: {"textures": {"particle": "demo:dot"}},
                      "assets/demo/textures/dot.png": PIXEL})
        report, staged = port_art.stage(self.port, [self.jar], served=True)
        self.assertEqual(report["resolved"], 2)
        self.assertFalse(staged)

    def test_reject_ambiguous_missing_recursive_and_unsafe_models(self):
        self.native("moddedmc/display_parts.json", {"head": "demo:head"})
        path = "assets/demo/models/head.json"
        self.release({path: {"parent": "demo:head"}})
        with self.assertRaisesRegex(ValueError, "circular model parent"):
            port_art.stage(self.port, [self.jar])
        with self.assertRaisesRegex(ValueError, "multiple archives supply"):
            port_art.stage(self.port, [self.jar, self.jar])
        with patch.object(port_art, "ASSET_LIMIT", 22), self.assertRaisesRegex(ValueError, "exceeds"):
            port_art.stage(self.port, [self.jar])
        for model, reason in (({"parent": "demo:../x"}, "invalid model reference"),
                              ({"textures": {"layer": "demo:absent"}}, "head.json: missing .*absent.png"),
                              ({"loader": "forge:obj"}, "unsupported model")):
            with self.subTest(model=model), self.assertRaisesRegex(ValueError, reason):
                self.release({path: model})
                port_art.stage(self.port, [self.jar])
        self.native("moddedmc/display_parts.json", {"head": {"obj": "demo:models/mesh.obj"}})
        with self.assertRaisesRegex(ValueError, "head: invalid OBJ display part"):
            port_art.stage(self.port, [self.jar])
