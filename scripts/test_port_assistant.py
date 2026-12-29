"""Exercise the read-only workflow on a local checkout and an untrusted synthetic release."""

from contextlib import redirect_stderr, redirect_stdout
import hashlib
import io
import json
from pathlib import Path
import subprocess
import sys
from unittest.mock import patch
import zipfile

import fast_scenario
import importer_cohort
import mmc_port
import port_actions
import port_context
import port_failure
import port_trial
from port_test_fixture import JavaFixture


class PortAssistantTest(JavaFixture):
    def setUp(self):
        super().setUp()
        for module in (port_context, fast_scenario, port_trial):
            self.enterContext(patch.object(module, "ROOT", self.root))
        self.enterContext(patch.object(port_actions, "TESTS", self.root / "tests"))
        self.write("mods/demo/Cargo.toml", '[package]\nname="demo"\n')
        self.checklist = self.write("docs/MECHANICS.md", """## demo
- [ ] Powered mill returns excess grain
  [survival](../tests/scenarios/paid-mill.txt)
  [screen](../tests/client/demo/paid-mill.txt)
- [x] Powered mill can stop
  [other](../tests/scenarios/stopped.txt)
## demo2
- [ ] Powered mill returns excess grain
""")

    def write(self, name, text):
        path = self.root / name
        path.parent.mkdir(exist_ok=True, parents=True)
        path.write_text(text, encoding="utf-8")
        return path

    def run_cli(self, *args, error=None, exit_code=0):
        out, err = io.StringIO(), io.StringIO()
        with redirect_stdout(out), redirect_stderr(err):
            if error:
                with self.assertRaises(SystemExit) as result:
                    mmc_port.main(args)
                self.assertNotEqual(result.exception.code, 0)
                self.assertIn(error, err.getvalue())
                return
            self.assertEqual(mmc_port.main(args), exit_code, out.getvalue())
        return json.loads(out.getvalue())

    def paired_draft(self):
        return {
            "format": 1,
            "actors": {"KEEPER": {"native": "ColumnNameKeeper", "stock": "TestClient"}},
            "rows": [
                {"kind": "clock", "age": 0, "native_receipt_id": 6659001,
                 "native_timeout": 45, "native_ack": {"mode": "none"}},
                {"kind": "clock", "age": 5, "native_receipt_id": 6659002,
                 "native_timeout": 45, "native_ack": {"mode": "prejoin", "timeout": 45}},
                {"kind": "marker", "marker": "COLNAME_REAL_FUNDED", "native_timeout": 45,
                 "command": ('execute if entity @a[name=@PORT_KEEPER@,gamemode=survival,limit=1] '
                             'if data entity @PORT_KEEPER@ Inventory[{Slot:0b,id:"minecraft:water_bucket",count:1}] '
                             'run say COLNAME_REAL_FUNDED')},
                {"kind": "clock", "age": 29, "native_receipt_id": 6659003,
                 "native_timeout": 45, "native_ack": {"mode": "joined", "timeout": 45}},
                {"kind": "clock", "age": 29, "native_receipt_id": 6659004,
                 "native_timeout": 45, "native_ack": {"mode": "none"}},
            ],
        }

    def paired_cli(self, raw, *extra, error=None):
        path = self.root.resolve() / "paired.json"
        path.write_bytes(raw)
        return self.run_cli("paired-fragments", str(path), "--bytes", str(len(raw)),
                            "--sha256", hashlib.sha256(raw).hexdigest(), *extra, error=error)

    def test_paired_fragments_are_explicit_drafts_not_preflight_or_actions(self):
        candidate = self.paired_draft()
        raw = json.dumps(candidate).encode()
        with (patch.object(port_context, "port_info", side_effect=AssertionError("source lookup")),
              patch.object(subprocess, "run", side_effect=AssertionError("execution"))):
            report = self.paired_cli(raw)
            self.assertEqual(self.paired_cli(raw), report)
        self.assertTrue(report["draft"])
        self.assertFalse(report["admission"])
        self.assertFalse(report["syntax_checked"])
        self.assertEqual(report["gameplay"], "not_run")
        self.assertEqual(report["input_raw_sha256"], hashlib.sha256(raw).hexdigest())
        self.assertEqual(report["input_bytes"], len(raw))
        zero, prejoin, marker, joined, repeated = report["fragments"]
        self.assertEqual(zero["native"], [
            r"await-cmd 45 ^Completed overworld game time 6659001: 0 tick\(s\)$ && tick query completed 6659001",
        ])
        self.assertEqual(prejoin["native"], [
            r"await 45 ^The game is sprinting$",
            r"await-cmd 45 ^Completed overworld game time 6659002: 5 tick\(s\)$ && tick query completed 6659002",
        ])
        command = candidate["rows"][2]["command"]
        self.assertEqual(marker["native"], [
            r"await-cmd 45 \bCOLNAME_REAL_FUNDED$ && " + command.replace("@PORT_KEEPER@", "ColumnNameKeeper"),
        ])
        self.assertEqual(marker["stock"], [
            "cmd " + command.replace("@PORT_KEEPER@", "TestClient"), r"expect \bCOLNAME_REAL_FUNDED$",
        ])
        self.assertEqual(joined["native"], [
            r"await 45 commands\.tick\.sprint\.report",
            r"await-cmd 45 ^Completed overworld game time 6659003: 29 tick\(s\)$ && tick query completed 6659003",
        ])
        for fragment, age in ((zero, 0), (prejoin, 5), (joined, 29), (repeated, 29)):
            self.assertEqual(fragment["stock"], [
                "completed-clock", "cmd time query gametime", rf"expect ^The game time is {age} tick\(s\)$",
            ])
        self.assertEqual(repeated["native"], [
            r"await-cmd 45 ^Completed overworld game time 6659004: 29 tick\(s\)$ && tick query completed 6659004",
        ])
        candidate["rows"][3]["native_ack"]["mode"] = "joined_either"
        either = self.paired_cli(json.dumps(candidate).encode())["fragments"][3]["native"]
        self.assertEqual(either, [r"await 45 (?:commands\.tick\.sprint\.report|Sprint completed with )",
                                  joined["native"][1]])

        # The existing Native parser still validates complete authored source.
        scenario = self.write("tests/scenarios/fragment.txt", "\n".join([
            "start frozen", *zero["native"], "cmd tick sprint 5t", *prejoin["native"],
            "botstart ColumnNameKeeper", *marker["native"],
            "cmd tick sprint 24t", *joined["native"], "stop", "start frozen",
            *repeated["native"], "stop",
        ]) + "\n")
        self.assertTrue(fast_scenario.read_strict_scenario(scenario)[0])
        bad = self.write("tests/scenarios/actorless-fragment.txt", "\n".join([
            "start frozen", "cmd tick sprint 24t", *joined["native"], "stop",
        ]) + "\n")
        with self.assertRaisesRegex(ValueError, "actorless sprint completion report"):
            fast_scenario.read_strict_scenario(bad)

        # A draft cannot be substituted for fixture checks (including verify's
        # existing separate checks subprocess).
        self.run_cli("checks", "demo", "--draft-paired-fragments", str(scenario), error="unrecognized arguments")
        self.paired_cli(raw, "--offset", "1", error="full ordered draft")

    def test_paired_fragments_exact_single_tagged_marker_context(self):
        # Five reviewed Train predeparture marker forms. The first three
        # share the exact same observation body; one uses a later positioned
        # clause, and the last uses the distinct far marker. No fixture write.
        same_dock = (
            "execute at @e[type=minecraft:marker,tag=mmc_departure_dock,limit=1] if "
            "entity "
            "@e[type=minecraft:item_display,nbt={item:{components:{\"minecraft:item_model"
            "\":\"create:moddedmc/parts/bogey/small\"}}},distance=..0.01] if block 4 152 0 "
            "minecraft:air if block 4 153 0 minecraft:air if block 5 152 0 minecraft:air "
            "if block 5 153 0 minecraft:air if data entity @PORT_PAYER@ "
            "Inventory[{Slot:2b,id:\"create:super_glue\",count:1,components:{\"minecraft:da"
            "mage\":1}}] unless data entity @PORT_PAYER@ "
            "Inventory[{Slot:2b}].components.\"minecraft:custom_data\" unless data entity "
            "@PORT_PAYER@ Inventory[{Slot:-106b}] if data entity @PORT_PAYER@ "
            "Inventory[{Slot:8b,id:\"minecraft:stick\",count:1,components:{\"minecraft:cust"
            "om_data\":{DepartureWitness:7499}}}] unless entity "
            "@e[type=minecraft:item,x=-15,y=149,z=-8,dx=30,dy=11,dz=18] run say "
        )
        outside_lookahead = (
            "execute at @e[type=minecraft:marker,tag=mmc_departure_dock,limit=1] if "
            "entity "
            "@e[type=minecraft:item_display,nbt={item:{components:{\"minecraft:item_model"
            "\":\"create:moddedmc/parts/bogey/small\"}}},distance=4.6..5.2] positioned "
            "~-4.875 ~ ~ if entity "
            "@e[type=minecraft:item_display,nbt={item:{components:{\"minecraft:item_model"
            "\":\"create:moddedmc/parts/bogey/small\"}}},distance=..0.35] if block 4 152 0 "
            "minecraft:air if block 4 153 0 minecraft:air if block 5 152 0 minecraft:air "
            "if block 5 153 0 minecraft:air if data entity @PORT_PAYER@ "
            "Inventory[{Slot:2b,id:\"create:super_glue\",count:1,components:{\"minecraft:da"
            "mage\":1}}] unless data entity @PORT_PAYER@ "
            "Inventory[{Slot:2b}].components.\"minecraft:custom_data\" unless data entity "
            "@PORT_PAYER@ Inventory[{Slot:-106b}] if data entity @PORT_PAYER@ "
            "Inventory[{Slot:8b,id:\"minecraft:stick\",count:1,components:{\"minecraft:cust"
            "om_data\":{DepartureWitness:7499}}}] unless entity "
            "@e[type=minecraft:item,x=-15,y=149,z=-8,dx=30,dy=11,dz=18] run say "
            "DepartureOutsideLookaheadDepartedAndStopped"
        )
        far_dock = (
            "execute at @e[type=minecraft:marker,tag=mmc_departure_far,limit=1] if "
            "entity "
            "@e[type=minecraft:item_display,nbt={item:{components:{\"minecraft:item_model"
            "\":\"create:moddedmc/parts/bogey/small\"}}},distance=..0.01] if data entity "
            "@PORT_PAYER@ "
            "Inventory[{Slot:2b,id:\"create:super_glue\",count:1,components:{\"minecraft:da"
            "mage\":1}}] unless data entity @PORT_PAYER@ "
            "Inventory[{Slot:2b}].components.\"minecraft:custom_data\" unless data entity "
            "@PORT_PAYER@ Inventory[{Slot:-106b}] if data entity @PORT_PAYER@ "
            "Inventory[{Slot:8b,id:\"minecraft:stick\",count:1,components:{\"minecraft:cust"
            "om_data\":{DepartureWitness:7499}}}] unless entity "
            "@e[type=minecraft:item,x=-15,y=149,z=-8,dx=30,dy=11,dz=18] run say "
            "DepartureFarStillRedNoMotion"
        )
        commands = [
            ("DepartureNearRedWarmNoMotion", same_dock + "DepartureNearRedWarmNoMotion"),
            ("DepartureNearRedColdSameDock", same_dock + "DepartureNearRedColdSameDock"),
            ("DepartureNearRedStillHeldNoFuelProofSetup", same_dock + "DepartureNearRedStillHeldNoFuelProofSetup"),
            ("DepartureOutsideLookaheadDepartedAndStopped", outside_lookahead),
            ("DepartureFarStillRedNoMotion", far_dock),
        ]
        candidate = {
            "format": 1,
            "actors": {"PAYER": {"native": "tester", "stock": "TestClient"}},
            "rows": [
                {"kind": "marker", "marker": marker, "command": command, "native_timeout": 30}
                for marker, command in commands
            ],
        }
        with (patch.object(port_context, "port_info", side_effect=AssertionError("source lookup")),
              patch.object(subprocess, "run", side_effect=AssertionError("execution"))):
            report = self.paired_cli(json.dumps(candidate).encode())
        self.assertTrue(report["draft"])
        self.assertFalse(report["admission"])
        self.assertFalse(report["syntax_checked"])
        self.assertEqual(report["gameplay"], "not_run")
        self.assertEqual(len(report["fragments"]), len(commands))
        for (marker, command), row in zip(commands, report["fragments"]):
            self.assertEqual(row["native"], [
                rf"await-cmd 30 \b{marker}$ && " + command.replace("@PORT_PAYER@", "tester"),
            ])
            self.assertEqual(row["stock"], [
                "cmd " + command.replace("@PORT_PAYER@", "TestClient"), rf"expect \b{marker}$",
            ])

    def test_paired_fragments_refuse_other_context_prefixes_and_actions(self):
        from port_check_steps import paired_fragments

        valid = "execute at @e[type=minecraft:marker,tag=mmc_dock,limit=1] "
        suffix = "unless entity @PORT_KEEPER@ run say COLNAME_REAL_FUNDED"
        candidate = self.paired_draft()
        candidate["rows"][2]["command"] = valid + suffix
        self.assertIn("execute at @e[type=minecraft:marker,tag=mmc_dock,limit=1] unless",
                      paired_fragments(candidate)[2]["native"][0])
        for prefix in (
            "execute at @e[type=minecraft:marker,tag=mmc_dock] ",
            "execute at @e[type=minecraft:marker,tag=mmc_dock,limit=2] ",
            "execute at @e[type=minecraft:marker,tag=*,limit=1] ",
            "execute at @e[type=minecraft:item_display,tag=mmc_dock,limit=1] ",
            "execute at @e[type=minecraft:marker,tag=mmc_dock,sort=nearest,limit=1] ",
            "execute at @a[tag=mmc_dock,limit=1] ",
            "execute as @e[type=minecraft:marker,tag=mmc_dock,limit=1] at @s ",
            "execute in minecraft:overworld at @e[type=minecraft:marker,tag=mmc_dock,limit=1] ",
            "execute positioned ~ ~ ~ ",
        ):
            candidate = self.paired_draft()
            candidate["rows"][2]["command"] = prefix + suffix
            with self.subTest(prefix=prefix), self.assertRaises(ValueError):
                paired_fragments(candidate)
        for bad in (
            "run say COLNAME_REAL_FUNDED",
            "positioned ~ ~ ~ unless entity @PORT_KEEPER@ run say COLNAME_REAL_FUNDED",
            "if entity @PORT_KEEPER@ run kill @e run say COLNAME_REAL_FUNDED",
        ):
            candidate = self.paired_draft()
            candidate["rows"][2]["command"] = valid + bad
            with self.subTest(bad=bad), self.assertRaises(ValueError):
                paired_fragments(candidate)

    def test_paired_fragments_reject_ambiguous_or_unpinned_candidates(self):
        from port_check_steps import paired_fragments

        raw = json.dumps(self.paired_draft()).encode()
        path = self.root.resolve() / "paired.json"
        path.write_bytes(raw)
        self.run_cli("paired-fragments", str(path), "--bytes", str(len(raw)),
                     "--sha256", "0" * 64, error="content pin mismatch")
        self.run_cli("paired-fragments", str(path), "--bytes", str(len(raw) + 1),
                     "--sha256", hashlib.sha256(raw).hexdigest(), error="pinned-size")
        self.paired_cli(b'{"format":1,"format":1,"actors":{},"rows":[]}', error="duplicate")
        for index, changes in (
            (0, {"age": False}),
            (0, {"age": -1}),
            (0, {"native_timeout": 0}),
            (0, {"native_receipt_id": 0}),
            (0, {"native_ack": {"mode": "none", "timeout": 45}}),
            (1, {"native_ack": {"mode": "joined", "timeout": True}}),
            (1, {"native_ack": {"mode": "guess", "timeout": 45}}),
            (2, {"marker": "OTHER_MARKER"}),
            (2, {"marker": "a.*"}),
            (2, {"command": "execute if loaded 0 0 0 run say COLNAME_REAL_FUNDED\nstop"}),
            (2, {"command": "execute if loaded 0 0 0 run setblock 0 0 0 stone run say COLNAME_REAL_FUNDED"}),
            (2, {"command": "execute if entity @PORT_UNKNOWN@ run say COLNAME_REAL_FUNDED"}),
            (2, {"command": "execute if entity @PORT_KEEPER run say COLNAME_REAL_FUNDED"}),
            (2, {"command": "execute if entity @port_KEEPER@ run say COLNAME_REAL_FUNDED"}),
            (2, {"command": "execute if entity x@PORT_KEEPER@ run say COLNAME_REAL_FUNDED"}),
            (3, {"native_receipt_id": 6659002}),
            (3, {"tick": 24}),
        ):
            candidate = self.paired_draft()
            candidate["rows"][index].update(changes)
            with self.subTest(index=index, changes=changes), self.assertRaises(ValueError):
                paired_fragments(candidate)
        candidate = self.paired_draft()
        candidate["rows"].append(candidate["rows"][2])
        with self.assertRaisesRegex(ValueError, "duplicate paired fragment marker"):
            paired_fragments(candidate)
        candidate = self.paired_draft()
        candidate["actors"]["OTHER"] = {"native": "Other", "stock": "Another"}
        with self.assertRaisesRegex(ValueError, "unused paired fragment actor"):
            paired_fragments(candidate)
        candidate["actors"]["OTHER"]["stock"] = "testclient"
        with self.assertRaisesRegex(ValueError, "duplicate paired fragment actor"):
            paired_fragments(candidate)

    def test_moved_row_links_only_its_checks_and_finds_handwritten_and_sdk_code(self):
        self.write("mods/demo/module-lock.json", json.dumps({"modules": {"mill": {"path": "src/mill_data.rs"}}}))
        self.write("mods/demo/src/mill_data.rs", "pub fn powered_mill_returns_grain() {}\n")
        self.write("mods/demo/src/powered_mill.rs", """
fn return_grain() {
    let api = inventory::require_items()?;
    api.retire_to_ground(grain);
}
""")
        self.write("api/src/inventory.rs", """
pub fn require_items() -> Result<Items, Error> { Ok(Items) }
impl Other {
    pub fn retire_to_ground(self, fluid: u32) -> bool { false }
}
impl Items {
    pub fn retire_to_ground(self, grain: u32) -> bool { true }
}
""")
        self.write("tests/scenarios/paid-mill.txt", "# -Seed 987\nmods target/mods/demo.mmc\nstart\nstop\n")
        self.write("tests/scenarios/demo-mill.txt", "start\nbot-await 5 ready\nstop\n")
        self.write("tests/scenarios/other-mill.txt", "start\nstop\n")
        self.write("tests/client/demo/paid-mill.txt", "start\nstop\n")
        result = self.run_cli("next", "demo", "mill")
        self.assertEqual((result["matches"], result["open"]), (1, 1))
        key = result["rows"][0]["key"]
        original = self.checklist.read_text()
        self.checklist.write_text("\n\n" + original)
        report = self.run_cli("slice", "demo", key)
        self.assertEqual(report["rows"][0]["line"], 4)
        self.assertEqual([r["symbol"] for r in report["rust_search"]], ["return_grain"])
        self.assertEqual(report["sdk_search"][0]["source"], "receiver")
        self.assertEqual(report["sdk_search"][0]["owner"], "Items")
        tests = report["checks"]
        self.assertEqual(tests["client"]["matches"][0]["name"], "demo/paid-mill")
        self.assertEqual(tests["client"]["matches"][0]["stock_mode"], "reuse")
        self.assertNotIn("syntax_checked", tests["client"])
        paid, nearby = tests["scenarios"]["matches"]
        self.assertEqual((paid["name"], paid["seed"], paid["boots"]), ("paid-mill", "987", 1))
        self.assertEqual(paid["declared_packages"], ["demo.mmc"])
        self.assertEqual(nearby["source"], "filename")
        self.assertIn("unknown bot-await", nearby["v3_issue"])
        self.checklist.write_text(original.replace("returns excess", "deposits"))
        self.run_cli("slice", "demo", key, error="stale or ambiguous")
        self.run_cli("next", "../demo", error="local port")
        self.run_cli("slice", "demo", "mill", "--limit", "0", error="--limit")

    def test_only_explicit_harness_parses_the_selected_client_files(self):
        path = self.write("tests/client/demo/paid-mill.txt", "start\nrestart\nstop\n")
        self.write("tests/client/demo-grain.txt", "start\nstop\n")
        args = ("slice", "demo", "excess", "--limit", "1", "--harness", str(Path(sys.executable).resolve()))
        with patch.object(importer_cohort, "stock_syntax") as parse:
            tests = self.run_cli(*args)["checks"]["client"]
            self.assertEqual(tests["matches"][0]["stock_mode"], "single")
            self.assertEqual(tests["syntax_checked"], 1)
            parse.assert_called_once_with(Path(sys.executable).resolve(), [path], self.root)
            parse.side_effect = ValueError("invalid fixture on line 2")
            report = self.run_cli(*args)
            self.assertIn("line 2", report["checks"]["client"]["syntax_issue"])
            self.assertNotIn("syntax_checked", report["checks"]["client"])

    def test_checks_block_empty_incomplete_and_off_page_failures_but_keep_good_selections(self):
        self.checklist.write_text("## demo\n- [ ] Unlinked mill\n")
        empty = self.run_cli("checks", "demo", "Unlinked", exit_code=1)
        self.assertFalse(empty["ok"])
        self.assertIn("--native", empty["blockers"]["empty"])
        self.write("tests/scenarios/mill.txt", "mods target/mods/demo.mmc\nstart\nstop\n")
        args = ["checks", "demo", "--native", "mill"]
        partial = self.run_cli(*args, "--native", "missing", "--limit", "1", exit_code=1)
        self.assertIn("issues", partial["blockers"])
        self.assertEqual(partial["first_issue"]["name"], "missing")
        self.assertEqual(partial["first_issue"]["offset"], 1)
        self.assertEqual(partial["batches"][0]["selection_args"], ["--scenario", "mill"])
        self.assertTrue(self.run_cli(*args)["ok"])
        self.write("tests/client/stock.txt", "start\nclient join\nstop\n")
        stock = self.run_cli("checks", "demo", "--stock", "stock", exit_code=1)
        self.assertEqual(set(stock["blockers"]), {"needs_kit", "unchecked_stock_syntax"})
        self.write("tests/client/stock.txt", "# packages: demo.mmc\nstart\nclient join\nstop\n")
        with patch.object(importer_cohort, "stock_syntax"):
            ready = self.run_cli("checks", "demo", "--stock", "stock", "--harness", str(Path(sys.executable).resolve()))
        self.assertTrue(ready["ok"])

    def test_checks_keep_kits_separate_and_reject_only_bad_cases(self):
        self.write("tests/scenarios/paid-mill.txt", "# -Seed 42\nmods target/mods/demo.mmc\nstart\nstop\n")
        self.write("tests/scenarios/other.txt", "mods target/mods/peer.mmc\nstart\nstop\n")
        self.write("tests/scenarios/demo-grain.txt", "start\nstop\n")
        self.write("tests/client/demo/paid-mill.txt", "start\ncmd give player peer:grain\nclient join\nstop\n")
        self.write("tests/client/broken.txt", "start\nclient unsupported\nstop\n")
        self.write("mods/peer/Cargo.toml", '[package]\nname="peer"\n')
        self.write("mods/peer/resources/assets/peer/lang/en_us.json", "{}")
        args = ["checks", "demo", "excess", "--native", "other", "--stock", "broken"]
        def validate(_, paths, root):
            if any(p.name == "broken.txt" for p in paths):
                raise ValueError("invalid client action")
        with patch.object(importer_cohort, "stock_syntax", side_effect=validate):
            report = self.run_cli(*args, "--harness", str(Path(sys.executable).resolve()), exit_code=1)
        self.assertEqual((report["selected"], report["issues"], report["batch_count"]), (4, 1, 2))
        rows = {c["name"]: c for c in report["cases"]}
        self.assertNotIn("demo-grain", rows)
        self.assertEqual(rows["paid-mill"]["seed"], "42")
        self.assertTrue(rows["demo/paid-mill"]["syntax_checked"])
        self.assertTrue(rows["demo/paid-mill"]["needs_kit"])
        self.assertEqual(rows["demo/paid-mill"]["setup_leads"]["peer"]["line"], 2)
        self.assertIn("invalid client action", rows["broken"]["issue"])
        self.assertTrue(all(b["selection_args"][0] == "--scenario" for b in report["batches"]))
        self.run_cli("checks", "demo", "mill", error="expected one checklist row")
        self.run_cli("checks", "demo", "--native", "../elsewhere", error="fixture name")
        kit = self.root / "kit"
        kit.mkdir()
        with zipfile.ZipFile(kit / "demo.mmc", "w") as package:
            package.writestr("mod.json", '{"id":"demo"}')
        checked = self.run_cli("checks", "demo", "excess", "--native", "other", "--mods-directory", str(kit), exit_code=1)
        self.assertEqual(checked["issues"], 2)
        self.assertEqual(checked["cases"][2]["missing"], ["peer.mmc"])
        self.assertEqual(checked["batches"][0]["selection_args"], ["--scenario", "paid-mill"])
        self.write("tests/client/demo/paid-mill.txt", "config-file missing.txt input.txt\nstart\nclient join\nstop\n")
        self.assertIn("missing", self.run_cli("checks", "demo", "excess", exit_code=1)["cases"][1]["issue"])

    def test_checks_surface_all_tp_wait_position_pairs_and_testkit_errors_without_harness(self):
        self.write("tests/client/demo/multi-tp.txt", "\n".join([
            "# packages: demo.mmc",
            "start", "client join",
            "cmd tp TestClient 4.5 152 8 0 35",
            'client wait_position {"pos":[4.5,152,8],"tolerance":0.2}',
            "cmd tp TestClient 12.5 152 8 0 35",
            'client wait_position {"pos":[12.5,152,8],"tolerance":0.2}',
            "cmd tp TestClient 12.5 152 11 0 35",
            'client wait_position {"pos":[12.5,152,11],"tolerance":0.2}',
            "cmd tp TestClient 4.5 152 11 0 35",
            'client wait_position {"pos":[4.5,152,11],"tolerance":0.2}',
            "stop",
        ]) + "\n")
        self.write("tests/client/demo/good.txt", "\n".join([
            "# packages: demo.mmc",
            "start", "client join",
            "cmd tp TestClient 4.5 152 8.0 0 35",
            'client wait_position {"pos":[4.5,152,8],"tolerance":0.2}',
            "stop",
        ]) + "\n")
        report = self.run_cli("checks", "demo", "--stock", "demo/multi-tp", "--stock", "demo/good", exit_code=1)
        self.assertEqual((report["selected"], report["issues"], report["batch_count"]), (2, 1, 1))
        rows = {c["name"]: c for c in report["cases"]}
        issue = rows["demo/multi-tp"]["issue"]
        for snippet in ("4 preflight issues", "lines 4->5:", "lines 6->7:", "lines 8->9:", "lines 10->11:",
                        "use Z=8.0", "use Z=11.0"):
            self.assertIn(snippet, issue)
        self.assertNotIn("issue", rows["demo/good"])
        self.assertEqual(report["batches"][0]["selection_args"], ["--scenario", "demo/good"])

    def test_checks_route_alternate_profiles_and_never_offer_a_partial_page(self):
        header = "mods target/mods/demo.mmc\n"
        for name, body in (("one", "start\nstop"), ("two", "start\nstop"),
                           ("cold", "start-crash host_after_transfer_commit\nawait-crash"),
                           ("keep", "start\nstop keep"), ("data", "datapack tests/fixtures/demo data\nstart\nstop"),
                           ("typo", "start\nstop later"), ("bad", "start-crash other\nunknown\nawait-crash")):
            self.write(f"tests/scenarios/{name}.txt", header + body + "\n")
        self.write("tests/scenarios/implicit.txt", "start\nstop\n")
        names = ["one", "two", "cold", "keep", "data", "typo", "bad", "implicit"]
        args = ["checks", "demo", *(word for name in names for word in ("--native", name))]
        page = self.run_cli(*args, "--limit", "1", exit_code=1)
        self.assertEqual((page["omitted"], page["next_offset"]), (7, 1))
        self.assertNotIn("selection_args", page["batches"][0])
        report = self.run_cli(*args, "--limit", "10", exit_code=1)
        self.assertEqual((report["standalone"], report["issues"], report["needs_kit"]), (2, 2, 1))
        normal, cold = report["batches"]
        self.assertEqual((normal["runner"], cold["runner"]), ("python-v3", "pwsh-v2"))
        self.assertIn("--pwsh", cold["requires"])
        self.assertEqual(cold["selection_args"], ["--scenario", "cold", "--scenario", "keep"])
        self.assertIn("unsupported capsule operation", report["cases"][6]["issue"])
        self.assertEqual(report["cases"][4]["runner"], "scenario.ps1")

    def test_entity_uuid_width_in_scenarios_and_shared_steps(self):
        header = "mods target/mods/demo.mmc\nstart\n"
        def assertion(n):
            fields = ",".join([r"\s*-?\d+"] * n)
            return rf"await-cmd 20 following entity data: \[I;{fields}\]$ && data get entity CampTerrain UUID" + "\n"
        self.write("tests/fixtures/scenario-steps/uuid.txt", "# helper\n" + assertion(3))
        cases = {"bad-width": assertion(3), "bad-step": "steps uuid\n", "valid": assertion(4),
                 "unrelated": assertion(3).replace(" UUID", " Pos"),
                 "alternative": assertion(3).replace("following", "other|following")}
        for name, step in cases.items():
            self.write(f"tests/scenarios/{name}.txt", header + step + "stop\n")
        report = self.run_cli("checks", "demo", *(x for name in cases for x in ("--native", name)), exit_code=1)
        issues = {r["name"]: r["issue"] for r in report["cases"] if r.get("issue")}
        self.assertEqual(set(issues), {"bad-width", "bad-step"}, issues)
        self.assertIn("bad-width.txt:3: entity UUID needs 4", issues["bad-width"])
        self.assertIn("uuid.txt:2: entity UUID needs 4", issues["bad-step"])

    def test_checks_reject_unknown_standalone_bot_verb_in_parents_and_helpers(self):
        # Read the actual tracked Bot dispatcher, not a second hand-maintained
        # list. No client, server, or new Bot binary needs to be launched.
        dispatch = Path(__file__).resolve().parents[1] / "engine/moddedmc-bot/src/main.rs"
        source = dispatch.read_text(encoding="utf-8")
        names = port_context.standalone_bot_verbs(source)
        self.assertIn("drop-item", names)
        self.assertIn("inventory-click", names)
        self.assertNotIn("drop-stack", names)
        self.assertNotIn("inventory-within", names)  # A guard's string is not a verb.
        old_arm = '            "quit" => break,'
        self.assertEqual(source.count(old_arm), 1)
        self.assertIn("new-reviewed-verb", port_context.standalone_bot_verbs(
            source.replace(old_arm, '            "quit" | "new-reviewed-verb" => break,', 1)))
        with self.assertRaisesRegex(ValueError, "dispatch source shape changed"):
            port_context.standalone_bot_verbs(source.replace(old_arm, "            other => break,", 1))
        self.write("engine/moddedmc-bot/src/main.rs", source)
        header = "mods target/mods/demo.mmc\nstart\nbotstart tester\n"
        self.write("tests/scenarios/bad-bot.txt", header + "bot drop-stack\nstop\n")
        self.write("tests/scenarios/bad-bot-alternate.txt", header + "bot drop-stack\nstop keep\n")
        self.write("tests/fixtures/scenario-steps/bot-typo.txt", "# helper\nbot drop-stack\n")
        self.write("tests/scenarios/bad-bot-helper.txt", header + "steps bot-typo\nstop\n")
        self.write("tests/scenarios/valid-bot.txt", header +
                   "bot drop-item\nbot inventory-click 0 drop-stack\nstop\n")
        names = ("bad-bot", "bad-bot-alternate", "bad-bot-helper", "valid-bot")
        report = self.run_cli("checks", "demo", *(part for name in names for part in ("--native", name)), exit_code=1)
        self.assertEqual((report["selected"], report["issues"], report["batch_count"]), (4, 3, 1))
        cases = {row["name"]: row for row in report["cases"]}
        self.assertIn("tests/scenarios/bad-bot.txt:4: unknown standalone bot verb 'drop-stack'",
                      cases["bad-bot"]["issue"])
        self.assertIn("unknown standalone bot verb 'drop-stack'", cases["bad-bot-alternate"]["issue"])
        self.assertIn("tests/fixtures/scenario-steps/bot-typo.txt:2: unknown standalone bot verb 'drop-stack'",
                      cases["bad-bot-helper"]["issue"])
        self.assertNotIn("issue", cases["valid-bot"])
        self.assertEqual(report["batches"][0]["selection_args"], ["--scenario", "valid-bot"])

    def test_checks_admit_bounded_initial_json_datapack_in_native_v3(self):
        source = "tests/fixtures/paid-datapack"
        self.write(source + "/pack.mcmeta", '{"pack":{"description":"fixture"}}')
        self.write(source + "/data/example/recipe/paid.json", '{}')
        self.write("tests/scenarios/pack-paid.txt",
                   f"mods target/mods/demo.mmc\ndatapack {source} paid\nstart\nstop\n")
        report = self.run_cli("checks", "demo", "--native", "pack-paid")
        row, = report["cases"]
        self.assertEqual(row["runner"], "python-v3")
        self.assertNotIn("kit_issue", row)
        self.assertEqual(report["batches"][0]["selection_args"], ["--scenario", "pack-paid"])

    def test_mechanic_selector_prepares_exact_tracked_cases_and_rejects_stale_links(self):
        # Keep the setup's owned root, checklist and patched module paths; only isolate Git.
        from test_port_fast_tooling import PackModTests

        PackModTests()._with_isolated_git_fixture(lambda _root: self._exercise_mechanic_selector_prepares_exact_tracked_cases_and_rejects_stale_links())

    def _exercise_mechanic_selector_prepares_exact_tracked_cases_and_rejects_stale_links(self):
        self.write("tests/scenarios/paid-mill.txt", "# -Seed 42\nmods target/mods/demo.mmc\nstart\nstop\n")
        self.write("tests/scenarios/demo-grain.txt", "start\nstop\n")
        self.write("tests/client/demo/paid-mill.txt", "# packages: demo.mmc\nstart\nclient join\nstop\n")
        self.write("scripts/fast_scenario.py", "# fixture\n")
        self.write(".gitignore", "/cache/\n")
        self.write("kit/demo.mmc", "local package")
        for args in (["init", "-q"], ["add", "."], ["-c", "user.name=Test", "-c", "user.email=test@example.invalid",
                                                     "commit", "-qm", "inputs"]):
            subprocess.run(["git", *args], cwd=self.root, check=True)
        revision = importer_cohort.nb.git(self.root, "rev-parse", "HEAD").decode().strip()
        preview = self.run_cli("checks", "demo", "excess", exit_code=1)
        native, stock = preview["batches"]
        self.assertEqual(native["selection_args"], stock["selection_args"])
        self.assertEqual(stock["packages"], ["demo.mmc"])
        key = preview["mechanic"]["key"]
        out = self.root / "cache/draft"
        with patch.object(importer_cohort.nb, "ROOT", self.root), redirect_stdout(io.StringIO()):
            rc = importer_cohort.prepare_native([str(out), "--server", sys.executable, "--bot", sys.executable,
                                                "--mods-directory", str(self.root / "kit"), "--mechanic", "demo", key])
        self.assertEqual(rc, 0)
        actual, = json.loads((out / "native.json").read_bytes())["cases"]
        self.assertEqual((actual["name"], actual["seed"]), ("paid-mill", 42))
        selected, _ = importer_cohort.mechanic_selection(self.root, revision, ["demo", key], "client")
        self.assertEqual(selected, ["demo/paid-mill"])
        with self.assertRaisesRegex(ValueError, "quoted @key"):
            importer_cohort.mechanic_selection(self.root, revision, ["demo", "excess"], "client")
        self.checklist.write_text(self.checklist.read_text().replace("paid-mill.txt", "demo-grain.txt"))
        with self.assertRaisesRegex(ValueError, "approved regular file"):
            importer_cohort.mechanic_selection(self.root, revision, ["demo", key], "scenarios")

    def test_no_guess_between_similar_mechanics_or_stale_binding(self):
        self.write("mods/demo/hook-checks.json", json.dumps({
            "demo/Mill.pay()V": {"mechanic": ["demo", "Powered mill returns excess grain"],
                                 "scenarios": ["bound"], "review": "Field debit"}
        }))
        many = self.run_cli("slice", "demo", "mill")
        self.assertEqual(many["matches"], 2)
        self.assertNotIn("local_hook_notes", many)
        self.assertEqual(many["checks"]["scenarios"]["linked"], 0)
        one = self.run_cli("slice", "demo", "excess")
        self.assertEqual(one["local_hook_notes"], ["demo/Mill.pay()V"])
        self.assertTrue(any("stale" in gap for gap in one["gaps"]))
        self.assertTrue(all(not row["exists"] for row in one["checks"]["scenarios"]["matches"]))
        self.checklist.write_text("## demo\n- [ ] duplicate\n- [ ] duplicate\n")
        key = self.run_cli("next", "demo")["rows"][0]["key"]
        self.run_cli("slice", "demo", key, error="ambiguous")
        self.write("docs/PORT-IMPORT.md", "## Generated modules\nA\n## Administrative work\nB\n")
        self.assertEqual(self.run_cli("guide", "generated")["excerpt"], "## Generated modules\nA")

    def test_method_evidence_keeps_overloads_and_field_writers_distinct(self):
        self.compile_fixture({"demo/PoweredMill": """
            public class PoweredMill {
                static { if (System.nanoTime() != 0) throw new Error("never load this class"); }
                int paid;
                void credit(int n) { paid = n; }
                int use() { return pay(1); }
                int pay(int n) { if (n > paid) return 0; return n; }
                int pay(String name) { return 2; }
            }"""})
        jar = self.root / "release.jar"
        with zipfile.ZipFile(jar, "w") as archive:
            archive.write(self.root / "demo/PoweredMill.class", "demo/PoweredMill.class")
        pin = hashlib.sha256(jar.read_bytes()).hexdigest()
        self.write("mods/demo/module-lock.json", json.dumps({"sha256": pin, "modules": {}}))
        args = ["slice", "demo", "mill", "--jar", str(jar), "--owner", "PoweredMill", "--method"]
        self.run_cli(*args, "pay", error="overloads")
        data = self.run_cli(*args, "pay(I)I", "--callers")["java"]
        self.assertEqual(data["lock"], "matches")
        self.assertEqual(data["method"]["window"][0][0], 0)
        self.assertEqual(data["graph"]["callers"], ["demo/PoweredMill.use()I"])
        self.assertIn(["demo/PoweredMill.paid:I", "demo/PoweredMill.credit(I)V"], data["graph"]["field_writers"])
        with zipfile.ZipFile(jar, "a") as archive:
            archive.writestr("META-INF/MANIFEST.MF", "Manifest-Version: 1.0\nMulti-Release: true\n\n")
            archive.write(self.root / "demo/PoweredMill.class", "META-INF/versions/25/demo/PoweredMill.class")
        data = self.run_cli(*args[:-1])["java"]
        self.assertEqual(data["lock"], "differs")
        self.assertEqual(data["versioned_or_oversized"], ["demo/PoweredMill"])
        self.assertFalse(data["methods"])
        with zipfile.ZipFile(jar, "a") as archive:
            archive.writestr("../outside", "unexpected")
        self.run_cli(*args[:-1], error="invalid release member path")

    def test_stock_diagnosis_separates_a_crash_from_a_selector_miss(self):
        plan = dict(version=1, revision="f" * 40, tasks=[
            dict(kind="stock", id="stock", after=[], port=36200, rigs=False, scenarios=["oven", "club"],
                 kit={}, harness={}, rig={})])
        key = importer_cohort.digest_obj(plan)
        base = Path("run/importer-cohorts") / key
        self.write(base / "plan.json", json.dumps(plan))
        run = Path("cache/importer-cohorts") / key / "stock/club"
        self.write(run / "launcher.log", "Caused by: java.lang.NoSuchMethodError: private\n")
        failed = dict(case="club", step="client entity_bounds", reason="client disconnected before replying")
        reason = ("PREREQUISITE: No unique tracked minecraft:cod in requested cell: "
                  '{"cell":"1032, 203, 1033","matches":0,"chunk_loaded":true,'
                  '"nearest_of_type":[1032.5,202.971923828125,1033.5]}')
        missed = dict(case="oven", step="client entity_bounds", reason=reason)
        state = dict(status="failed", reports=[dict(run=None), dict(run=str(self.root / run))],
                     first=failed, other_failures=[missed])
        self.write(base / "stock/state.json", json.dumps(state))
        crash, miss = self.run_cli("diagnose", key)["details"]
        self.assertEqual((crash["group"], crash["launcher_signal"]), ("linkage", "NoSuchMethodError"))
        self.assertNotIn("private", str(crash))
        self.assertEqual(miss["group"], "entity")
        self.assertEqual(miss["cell"]["cell_delta"], [0, -1, 0])
        self.assertIn("adjacent", miss["cell"]["finding"])
        with patch.object(mmc_port, "prior_stock", return_value={}) as lookup:
            page = self.run_cli("diagnose", key, "--limit", "1", "--offset", "1")
            self.assertEqual((page["findings"], page["details"]), (2, [miss]))
            self.assertEqual(lookup.call_count, 1)
            self.assertEqual(lookup.call_args.args[3], "oven")

    def test_stock_marker_conditions_require_exact_fixture_command_and_expectation(self):
        plan = dict(version=1, revision="f" * 40, tasks=[
            dict(kind="stock", id="stock", after=[], port=36200, rigs=False, scenario="belt",
                 kit={}, harness={}, rig={})])
        key = importer_cohort.digest_obj(plan)
        base = Path("run/importer-cohorts") / key
        self.write(base / "plan.json", json.dumps(plan))
        prefix = "cmd execute " + "if block 5 150 7 create:belt " * 11
        command = prefix + "if entity @a[name=TestClient] run say Saved"
        fixture = self.write("tests/client/belt.txt", command + "\nexpect Saved$\n")
        first = dict(step="expect Saved$", reason="console did not match Saved$", previous=command[:300],
                     console=dict(line=1, output_lines=0))
        state = dict(status="failed", first=first, fixture_sha256=dict(belt=hashlib.sha256(fixture.read_bytes()).hexdigest()))
        self.write(base / "stock/state.json", json.dumps(state))
        entry = self.run_cli("diagnose", key)["details"][0]
        self.assertEqual(entry["conditions"][-1]["condition"], "if entity @a[name=TestClient]")
        fixture.write_text(command + "\nexpect Other$\n")
        self.assertNotIn("conditions", self.run_cli("diagnose", key)["details"][0])
        for suffix in ("if entity @a[tag=secret] run say Saved", "run say Other", "run kill @a"):
            fixture.write_text(prefix + suffix)
            state["fixture_sha256"]["belt"] = hashlib.sha256(fixture.read_bytes()).hexdigest()
            self.assertEqual(port_failure.stock_conditions(self.root, "belt", state, first), {})

    def test_recovers_only_the_admitted_source_of_a_truncated_native_condition(self):
        revision = "f" * 40
        manifest = dict(version=3, profile="importer", revision=revision, python_sha256="a" * 64,
                        server={}, bot={}, mods_directory="/unused", packages={}, asset_jars=[],
                        cases=[dict(name="hopper", seed=12345, port=30300)])
        encoded = json.dumps(manifest).encode()
        spec = dict(kind="native", id="native", after=[], jobs=1, python="/unused",
                    manifest=dict(sha256=hashlib.sha256(encoded).hexdigest()))
        plan = dict(version=1, revision=revision, tasks=[spec])
        key = importer_cohort.digest_obj(plan)
        base = Path("run/importer-cohorts") / key
        self.write(base / "plan.json", json.dumps(plan))
        self.write(base / "native/native.json", encoded.decode())
        batch = Path("run/native-batches") / importer_cohort.digest_obj(manifest)
        source = "tests/fixtures/scenario-steps/hopper_setup.txt"
        clause = "unless data entity miner Inventory[{Slot:7b}]"
        step = "await-cmd 10 PAID$ && execute " + "".join(
            f"if block {i} 63 4 minecraft:hopper " for i in range(8)) + clause + " run say PAID"
        admission = dict(revision=revision, blobs={})
        for name, text in [("tests/scenarios/hopper.txt", "start\nsteps hopper_setup\nstop\n"),
                           (source, f"await-cmd 4 BEFORE$ && execute {clause} run say BEFORE\n{step}\n")]:
            fixture = self.write(batch / "snapshot" / name, text)
            raw = fixture.read_bytes()
            admission["blobs"][name] = hashlib.sha1(f"blob {len(raw)}\0".encode() + raw).hexdigest()
        self.write(batch / "admitted.json", json.dumps(admission))
        first = dict(case="hopper", source=source, line=2, step=step[:240], reason="FAIL: await-cmd did not match")
        state = self.write(base / "native/state.json", json.dumps(dict(status="failed", first=first)))
        before = state.read_bytes()
        self.write(source, "different local revision\n")
        item, = self.run_cli("diagnose", key)["details"]
        self.assertEqual((item["marker"], len(item["conditions"]), item["omitted"]), ("PAID", 9, 0))
        self.assertEqual(item["conditions"][-1], dict(condition=clause, also_at=1))
        self.assertEqual(state.read_bytes(), before)
        for bad in (dict(source="../secret"), dict(line=1), dict(step=step[1:241])):
            info = port_failure.explain(self.root, key, spec, revision, {**first, **bad})
            self.assertNotIn("conditions", info)
        fixture.write_bytes(raw.replace(b"Slot:7b", b"Slot:8b"))
        item, = self.run_cli("diagnose", key)["details"]
        self.assertIn("snapshot_issue", item)
        self.assertNotIn("conditions", item)
        self.assertIsNone(port_failure.conditions(step.replace("say PAID", "kill @e")))
        self.assertIsNone(port_failure.conditions(step.replace("Slot:7b", 'Name:"if entity @e"')))

    def test_namespaced_output_hint_needs_an_exact_matching_vanilla_observation(self):
        step = r"await 15 ^\[bot\] expect inventory ok slot 36 minecraft:cobblestone 1$"
        reply = "[bot] expect inventory ok slot 36 cobblestone 1"
        def info(step, reply):
            return port_failure.explain(self.root, "", {}, "", dict(step=step, replies=[reply]))
        self.assertIn("registry key", info(step, reply)["advice"])
        self.assertFalse(info(step, reply.replace("36", "35")))
        self.assertFalse(info(step.replace("minecraft:", "demo:"), reply))

    def test_compare_worker_claims_by_exact_case_without_trusting_recorded_paths(self):
        def pin(char):
            return dict(path="/private/inaccessible", sha256=char * 64)

        def receipt(worker, package, *, warm=False, case="mill"):
            kit = dict(server=pin("a"), bot=pin("b"), packages={"mod.mmc": package * 64}, asset_jars=[])
            spec = dict(id=worker, after=[], kind="stock", harness=pin("c"), port=21001, rigs=False, kit=kit,
                        rig=dict(java=pin("d"), pwsh=pin("e"), companion=pin(package)),
                        **(dict(scenarios=["other", case]) if warm else dict(scenario=case)))
            plan = dict(version=1, revision=package * 40, tasks=[spec])
            digest = importer_cohort.digest_obj(plan)
            folder = Path(worker) / "run/importer-cohorts" / digest
            self.write(folder / "plan.json", json.dumps(plan))
            first = dict(case=case, step="client join", reason="assertion: inventory", replies=[package])
            state = dict(status="failed", first=first)
            if warm:
                state["fixture_sha256"] = {case: "f" * 64}
            self.write(folder / worker / "state.json", json.dumps(state))
            return digest

        prior, now = receipt("prior", "1"), receipt("current", "2", warm=True)
        args = ["diagnose", now, "--root", str(self.root / "current")]
        report = self.run_cli(*args, "--compare-with", prior, "--compare-root", str(self.root / "prior"))
        comparison = report["details"][0]["comparison"]
        self.assertEqual(comparison["package_changes"], ["mod.mmc"])
        self.assertEqual(comparison["changed"], ["companion", "packages", "preceding_cases", "recorded_replies", "revision"])
        self.assertIn("fixture", comparison["unknown"])
        self.assertIn("recorded_step", comparison["same"])
        self.assertNotIn("/private", str(report))
        other = receipt("other", "3", case="similar-mill")
        mismatch = self.run_cli(*args, "--compare-root", str(self.root / "other"), "--compare-with", other)
        self.assertIn("unavailable", mismatch["details"][0]["comparison"])
        self.run_cli(*args, "--compare-with", now, error="different claim")
        self.run_cli(*args, "--compare-task", "missing", error="require --compare-with")

    def test_cell_evidence_uses_floor_and_refuses_incomplete_or_nonfinite_samples(self):
        def inspect(**changes):
            sample = dict(cell="0, 0, 0", matches=0, chunk_loaded=True, nearest_of_type=[-0.01, -2.3, 0])
            return mmc_port.cell_observation("No unique tracked minecraft:husk in requested cell: "
                                             + json.dumps({**sample, **changes}))
        self.assertEqual(inspect()["nearest_cell"], [-1, -3, 0])
        self.assertIn("several", inspect()["finding"])
        self.assertIn("unloaded", inspect(chunk_loaded=False)["finding"])
        self.assertIn("multiple", inspect(matches=2)["finding"])
        self.assertIn("no tracked", inspect(nearest_of_type=None)["finding"])
        for bad in (dict(cell=None), dict(matches=True), dict(nearest_of_type=[1, 2]),
                    dict(nearest_of_type=[float("nan"), 0, 1]), dict(nearest_of_type=[True, 2, 3])):
            self.assertIsNone(inspect(**bad))

    def test_diagnosis_reads_claim_and_preserves_unconfirmed_status(self):
        plan = dict(version=1, revision="f" * 40, tasks=[
            dict(kind="native", id="native", after=[], jobs=1, python="/unused", manifest={})])
        key = importer_cohort.digest_obj(plan)
        base = Path("run/importer-cohorts") / key
        path = self.write(base / "plan.json", json.dumps(plan))
        state = self.write(base / "native/state.json", json.dumps(dict(
            status="failed", first=dict(case="flower", step="expect inventory ok slot 4 amethyst_shard 1",
                                        line=133, previous="click", replies=["got air 0"], reason="did not match"))))
        before = state.read_bytes()
        result = self.run_cli("diagnose", key)
        self.assertEqual(result["status"], "unconfirmed")
        item, = result["details"]
        self.assertEqual((item["group"], item["observed"], item["previous"]), ("inventory", ["got air 0"], "click"))
        self.assertEqual(state.read_bytes(), before)
        self.run_cli("diagnose", str(path), "--sha256", "0" * 64, error="changed plan")
        path.write_text(json.dumps({**plan, "revision": "b" * 40}))
        self.run_cli("diagnose", key, error="does not match")
