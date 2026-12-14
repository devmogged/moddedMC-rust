"""A staged server must be the one that ran the gameplay test."""

import argparse
import os
import tempfile
import tomllib
import unittest
from pathlib import Path

import port_server


class ServerTest(unittest.TestCase):
    def setUp(self):
        self.root = Path(self.enterContext(tempfile.TemporaryDirectory())).resolve()
        self.play = self.root / "play"
        self.binaries = self.root / "bin"
        for folder in (self.binaries, self.play / "mods", self.root / "verified/mods"):
            folder.mkdir(parents=True)
        for name in ("pack-dev", "moddedmc-bot"):
            (self.binaries / (name + (".exe" if os.name == "nt" else ""))).write_bytes(name.encode())
        asset = self.root / "art.jar"
        asset.write_bytes(b"dependency")
        original = self.root / "release.jar"
        original.write_bytes(b"release")
        self.args = argparse.Namespace(bin_dir=self.binaries, asset_jar=[asset])
        self.members = {"generated-one": (dict(sha256=port_server.digest(original), jar=str(original)), {})}
        product = self.root / "verified/mods/generated-one.mmc"
        product.write_bytes(b"product")
        self.dependency = self.play / "mods/dep.mmc"
        self.dependency.write_bytes(b"trusted dependency")
        scenario = self.root / "gameplay.txt"
        scenario.write_bytes(b"start\nstop\n")
        self.log = self.play / "scenario.log"
        self.log.write_text("".join(f"[mods] SHA256 {port_server.digest(p).upper()} {p.name}\n"
                                    for p in (product, self.dependency)) * 2)
        self.shared = dict(runtime=port_server.pin(self.args, self.members, {}),
                           dependencies={"dep": port_server.digest(self.dependency)},
                           gameplay_sha256=port_server.digest(scenario))

    def stage(self):
        return port_server.stage(self.root, self.root, self.play, self.args, self.members, self.shared)

    def test_stages_played_mods_and_ordered_assets_and_keeps_existing_world(self):
        root = self.stage()
        (root / "mods/.cache").mkdir()
        (root / "world").mkdir()
        server, assets = port_server.check(root)
        self.assertEqual(server.read_bytes(), b"pack-dev")
        self.assertEqual([p.read_bytes() for p in assets], [b"release", b"dependency"])
        networking = tomllib.loads((root / "pumpkin.toml").read_text())["networking"]
        self.assertEqual(networking["java"], {"address": "127.0.0.1:25565"})
        self.assertFalse(networking["bedrock"]["enabled"])
        self.assertEqual({p.name for p in (root / "mods").glob("*.mmc")}, {"generated-one.mmc", "dep.mmc"})
        with self.assertRaisesRegex(ValueError, "already exists"):
            self.stage()
        self.assertTrue((root / "world").is_dir())
        for path in (server, assets[1], root / "mods/dep.mmc", root / "gameplay.txt"):
            saved = path.read_bytes()
            path.write_bytes(b"changed")
            with self.assertRaises(ValueError):
                port_server.check(root)
            path.write_bytes(saved)
        (root / "mods/extra.mmc").write_bytes(b"unexpected")
        with self.assertRaisesRegex(ValueError, "mods differ"):
            port_server.check(root)

    def test_input_change_during_verification_cannot_publish_a_server(self):
        self.args.asset_jar[0].write_bytes(b"different build")
        with self.assertRaisesRegex(ValueError, "asset archives"):
            self.stage()
        self.assertFalse((self.root / "server").exists())

    def test_release_is_checked_even_when_no_local_server_is_requested(self):
        (self.root / "release.jar").write_bytes(b"other version")
        with self.assertRaisesRegex(ValueError, "release archives changed"):
            port_server.pin(self.args, self.members, self.shared)

    def test_disposable_probes_cannot_validate_a_different_generated_package(self):
        checked = port_server.played(self.log)
        checked["port-tag-probe"] = "a" * 64
        checked["generated-one"] = "b" * 64
        with self.assertRaisesRegex(ValueError, "generated-one changed between probes and gameplay"):
            port_server.gameplay_packages(self.play, self.members, self.shared, checked)

    def test_client_fixture_must_match_the_generated_one(self):
        scenario = self.root / "client-creative.txt"
        scenario.write_bytes(b"start\nstop\n")
        self.shared["client"] = {"sha256": port_server.digest(scenario)}
        root = self.stage()
        staged = root / scenario.name
        self.assertEqual(staged.read_bytes(), scenario.read_bytes())
        staged.write_bytes(b"other")
        with self.assertRaisesRegex(ValueError, "client scenario changed"):
            port_server.check(root)
        staged.unlink()
        with self.assertRaisesRegex(ValueError, "client scenario changed"):
            port_server.check(root)

    def test_post_restart_package_change_or_probe_blocks_staging(self):
        log = self.log.read_text()
        for name, reason in (("dep", "between boots"), ("probe", "package list")):
            self.log.write_text(log + f"[mods] SHA256 {'0' * 64} {name}.mmc\n")
            with self.assertRaisesRegex(ValueError, reason):
                self.stage()
            self.assertFalse((self.root / "server").exists())


if __name__ == "__main__":
    unittest.main()
