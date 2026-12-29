"""Selection and evidence for isolated client trials."""

import argparse
import contextlib
import io
import json
import os
import tempfile
import unittest
import zipfile
from pathlib import Path
from unittest.mock import patch

import importer_cohort
import port_actions
import port_checks
import port_clients
import port_trial


class LinuxGraphicsCapabilityEvidence(unittest.TestCase):
    def test_actual_software_egl_receipt_requires_complete_typed_pixel_evidence(self):
        observed = {"status": "ACTUAL_EGL_LLVMPIPE_PASS", "egl": [1, 5], "gl": [4, 5],
                    "vendor": "Mesa/X.org", "renderer": "llvmpipe (LLVM 15.0.6, 256 bits)",
                    "version": "4.5 (Core Profile) Mesa 22.3.6", "pixel_rgba": [64, 128, 191, 255]}
        def raw(row):
            return json.dumps(row, separators=(",", ":")).encode()
        self.assertEqual(port_clients._runtime_graphic_evidence(raw(observed)), observed)
        for alternate in ([], None, {**observed, "renderer": "arbitrary hardware"},
                          {**observed, "egl": [1, 4]}, {**observed, "gl": [4, 4]},
                          {**observed, "gl": [True, 5]}, {**observed, "pixel_rgba": [0, 0, 0, 0]},
                          {**observed, "pixel_rgba": [64, 128, 191, 256]},
                          {**observed, "version": "bad\nversion"}, {**observed, "unexpected": True}):
            with self.subTest(alternate=alternate):
                with self.assertRaises(ValueError):
                    port_clients._runtime_graphic_evidence(raw(alternate))
        with self.assertRaisesRegex(ValueError, "duplicate graphics evidence field"):
            port_clients._runtime_graphic_evidence(raw(observed)[:-1] + b',"renderer":"llvmpipe"}')

    def test_graphical_capability_failure_retains_private_phase_without_ready(self):
        import platform
        import sys
        if sys.platform != "linux" or platform.machine() != "x86_64":
            self.skipTest("Linux owner-private capability output semantics")
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp).resolve()
            out = root / "capability"
            def missing_tools(_, env, phase):
                self.assertEqual(env["PATH"], "/usr/local/bin:/usr/bin:/bin")
                phase("local-graphical-executables", missing_tools=["Xvfb"])
                raise ValueError("required graphical/audio executables missing")
            with patch.object(port_clients, "_runtime_graphic_probe", side_effect=missing_tools):
                with self.assertRaisesRegex(RuntimeError, "private bounded phase receipts"):
                    port_clients.verify_linux_stock_graphics(out)
            failure = json.loads((out / "graphics-capability-terminal.json").read_bytes())
            self.assertEqual(failure["phase"], "local-graphical-executables")
            self.assertEqual(failure["missing_tools"], ["Xvfb"])
            self.assertEqual(failure["failed_check"], "required graphical/audio executables missing")
            self.assertEqual(failure["status"], "failed")
            self.assertFalse(failure["runtime_ready"])
            self.assertFalse(failure["stock_gameplay_qualified"])
            self.assertFalse(failure["game_audio_qualified"])
            self.assertEqual((out / "graphics-capability-terminal.json").stat().st_mode & 0o077, 0)
            with self.assertRaisesRegex(ValueError, "new canonical private graphical"):
                port_clients.verify_linux_stock_graphics(out)
            second = root / "pulse"
            def failed_pulse(_, env, phase):
                phase("private-pulse-null-sink")
                raise ValueError("owned private Pulse null sink preflight failed")
            with patch.object(port_clients, "_runtime_graphic_probe", side_effect=failed_pulse):
                with self.assertRaisesRegex(RuntimeError, "private bounded phase receipts"):
                    port_clients.verify_linux_stock_graphics(second)
            pulse = json.loads((second / "graphics-capability-terminal.json").read_bytes())
            self.assertEqual(pulse["phase"], "private-pulse-null-sink")
            self.assertEqual(pulse["failed_check"], "owned private Pulse null sink preflight failed")
            self.assertFalse(pulse["game_audio_qualified"])




class ClientTrials(unittest.TestCase):
    def test_preflight_refuses_connected_restart_and_invalid_swap_before_boot(self):
        scene = self.tests / "actions.txt"
        def check(*actions):
            scene.write_text("\n".join(["start", "client join", *actions, "stop"]))
            importer_cohort.stock_fixture_sources(self.tests.parent.parent, scene)
        with self.assertRaisesRegex(ValueError, "actions.txt:3: client disconnect"):
            check("restart")
        with self.assertRaisesRegex(ValueError, "actions.txt:3: client disconnect"):
            check("restart # cold boot")
        with self.assertRaisesRegex(ValueError, "actions.txt:3: slot_click needs integer button"):
            check('client-step 16 slot_click {"slot":0,"button":6,"mode":"swap"}')
        check('client-step 16 slot_click {"slot":0,"button":1,"mode":"swap"}',
              "client disconnect", "restart", "client reconnect")

    def test_preflight_refuses_adjacent_literal_item_replace_success_missing_item_name(self):
        scene = self.tests / "item-replace.txt"
        # These seven adjacent command/reply pairs occurred in the prior
        # authored Chain and Ground stock bodies (not seven stock run failures).
        commands = (
            "cmd item replace entity TestClient hotbar.0 with "
            "create:belt_connector[minecraft:custom_data={DrainChain:980}] 1",
            "cmd item replace entity TestClient hotbar.2 with "
            "create:item_drain[minecraft:custom_data={DrainChain:983}] 1",
            "cmd item replace entity TestClient hotbar.1 with "
            "minecraft:honey_bottle[minecraft:custom_data={DrainChain:981}] 1",
            "cmd item replace entity TestClient hotbar.3 with "
            "minecraft:amethyst_shard[minecraft:custom_data={DrainChain:982}] 1",
            "cmd item replace entity TestClient hotbar.0 with "
            "create:belt_connector[minecraft:custom_data={DrainGround:1001}] 1",
            "cmd item replace entity TestClient hotbar.2 with "
            "create:item_drain[minecraft:custom_data={DrainGround:1003}] 1",
            "cmd item replace entity TestClient hotbar.3 with "
            "minecraft:amethyst_shard[minecraft:custom_data={DrainGround:1002}] 1",
        )
        bad = "expect Replaced a slot on TestClient$"

        def check(*steps):
            scene.write_text("\n".join(["start", "client join", *steps, "stop"]), encoding="utf-8")
            return importer_cohort.stock_fixture_sources(self.tests.parent.parent, scene)

        for command in commands:
            with self.subTest(command=command), self.assertRaisesRegex(
                    ValueError, r"item-replace\.txt:3->4: item replace entity success includes"):
                check(command, bad)
        with self.assertRaisesRegex(ValueError, r"item-replace\.txt:3->6: item replace entity success includes"):
            check(commands[0], "# logical adjacency", "", bad)
        with self.assertRaisesRegex(ValueError, "item replace entity success includes"):
            check(commands[0], bad.replace("Replaced", "^Replaced"))

        for steps in (
            (commands[0], r"expect Replaced a slot on TestClient with \[Mechanical Belt\]$"),
            (commands[0], bad.removesuffix("$")),
            (commands[0], bad.replace("TestClient$", "other$")),
            (commands[0], bad.replace("TestClient$", r"TestClient.*$")),
            (commands[0].replace("entity TestClient", "entity @s"), bad),
            (commands[0].replace("entity TestClient", "entity other"), bad),
            ("cmd say Replaced a slot on TestClient", bad),
            (commands[0], "cmd say Replaced a slot on TestClient", bad),
            (commands[0], "client wait_chunks", bad),
            ("# no previous command", bad),
        ):
            with self.subTest(steps=steps):
                check(*steps)


    def test_preflight_refuses_adjacent_observed_three_word_entity_uuid_matchers(self):
        scene = self.tests / "uuid.txt"
        command = "cmd data get entity TestClient UUID"
        three = r"expect \[I; -?[0-9]+, -?[0-9]+, -?[0-9]+\]"
        four = r"expect \[I; -?[0-9]+, -?[0-9]+, -?[0-9]+, -?[0-9]+\]"
        blaze = r"expect following entity data: \[I;\s*-?\d+,\s*-?\d+,\s*-?\d+\]$"
        item = "cmd data get entity @e[type=minecraft:item,limit=1] Thrower"
        armor = "cmd data get entity @e[type=minecraft:armor_stand,tag=qbagstand,limit=1] UUID"
        # Mirror the actual named scalar Native feedback in adjacent Stock.
        named = "expect Armor Stand has the " + blaze.removeprefix("expect ")
        named_four = r"expect Armor Stand has the following entity data: \[I;\s*-?\d+,\s*-?\d+,\s*-?\d+,\s*-?\d+\]$"

        def check(*steps):
            scene.write_text("\n".join(["start", "client join", *steps, "stop"]), encoding="utf-8")
            return importer_cohort.stock_fixture_sources(self.tests.parent.parent, scene)

        # Exact RS Phase line 30/31 failed with a four-integer player UUID.
        # Related Blaze authored matcher was corrected before actual admission.
        for query, expect, field in ((command, three, "UUID"), (command, blaze, "UUID"),
                                     (item, three, "Thrower"), (armor, named, "UUID")):
            with self.subTest(field=field, expect=expect), self.assertRaisesRegex(
                    ValueError, rf"uuid\.txt:3->4: entity {field} needs 4 signed integer UUID IntArray entries"):
                check(query, expect)
        with self.assertRaisesRegex(ValueError, r"uuid\.txt:3->6: entity UUID needs 4 signed integer UUID IntArray entries"):
            check(command, "# logical adjacency", "", three)

        for steps in (
                (armor, named_four), (armor, named.replace("Armor Stand", "Armor.* Stand")),
                (armor.removesuffix(" UUID"), named), (armor + "[0]", named),
                (armor + " 1", named), (armor.replace("UUID", "Pos"), named),
                (armor, "cmd say observer", named), (armor, "client wait_chunks", named),
                (command, four), (item, four), (command, r"expect \[I;.*\]"),
                (command, r"expect \[I; -?[0-9]+, -?[0-9]+\]"),
                (command.replace("UUID", "Pos"), three),
                (command + "[0]", three), (command + " 1", three),
                (command.replace("TestClient", "@s"), three),
                (item.replace("minecraft:item", "minecraft:zombie"), three),
                ("cmd data get block 1 2 3 UUID", three),
                (command, "cmd say observer", three),
                (command, "client wait_chunks", three), ("# no previous query", three),
        ):
            with self.subTest(steps=steps):
                check(*steps)


    def test_preflight_flags_bare_integer_tp_wait_position_contradictions_with_exact_fixes(self):
        def check(lines, name="drain"):
            port_clients.check_client_actions(lines, name)

        # Single-axis Z, X, negative and both-axis contradictions (including aliases and comments).
        for label, tp_line, wp_line, expected in (
            ("z-bare", "cmd tp TestClient 4.5 152 8 0 35",
             'client wait_position {"pos":[4.5,152,8],"tolerance":0.2}',
             ("Z=8->8.5", "use Z=8.0 in cmd tp")),
            ("z-large", "cmd /minecraft:teleport TestClient 1031.5 150 1040 0 0 # move",
             'client wait_position {"pos":[1031.5,150,1040],"tolerance":0.2} # settle',
             ("Z=1040->1040.5", "use Z=1040.0 in cmd tp")),
            ("x-bare-default-tol", "cmd tp TestClient 8 152 4.5",
             'client wait_position {"pos":[8,152,4.5]}',
             ("X=8->8.5", "tol 0.1", "use X=8.0")),
            ("both-xz-bare", "cmd tp TestClient 4 152 8",
             'client wait_position {"pos":[4,152,8],"tolerance":0.5}',
             ("X=4->4.5, Z=8->8.5", "dist 0.7071 > tol 0.5", "use X=4.0, Z=8.0")),
            ("negative-bare", "cmd tp TestClient -4 152 -8",
             'client wait_position {"pos":[-4,152,-8],"tolerance":0.2}',
             ("X=-4->-3.5, Z=-8->-7.5", "use X=-4.0, Z=-8.0")),
            ("strict-below-boundary", "cmd tp TestClient 4.5 152 8 0 35",
             'client wait_position {"pos":[4.5,152,8],"tolerance":0.4999}',
             ("Z=8->8.5", "dist 0.5 > tol 0.4999")),
        ):
            with self.subTest(label=label), self.assertRaises(ValueError) as ctx:
                check(["start", "client join", tp_line, wp_line, "stop"], label)
            message = str(ctx.exception)
            self.assertIn(f"{label}:3->4:", message)
            for snippet in expected:
                self.assertIn(snippet, message)

        # Multiple bad pairs in one fixture produce one bounded report with every line and fix.
        four_pairs = [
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
        ]
        with self.assertRaises(ValueError) as ctx:
            check(four_pairs, "typed-fluid")
        report = str(ctx.exception)
        self.assertLessEqual(len(report), 760)
        for snippet in ("4 preflight issues", "lines 3->4:", "lines 5->6:", "lines 7->8:", "lines 9->10:",
                        "use Z=8.0", "use Z=11.0"):
            self.assertIn(snippet, report)

        # Very large numbers of issues stay strictly bounded with an omitted-count suffix.
        many_pairs = ["start", "client join"]
        for i in range(15):
            many_pairs.append(f"cmd tp TestClient 4.5 152 {8 + i} 0 35")
            many_pairs.append(f'client wait_position {{"pos":[4.5,152,{8 + i}],"tolerance":0.2}}')
        many_pairs.append("stop")
        with self.assertRaises(ValueError) as ctx:
            check(many_pairs, "many")
        bounded = str(ctx.exception)
        self.assertLessEqual(len(bounded), 760)
        self.assertRegex(bounded, r"\(\+\d+ more\)$")

        # Non-contradictions must never be flagged.
        allowed_cases = [
            # Explicit decimals in cmd tp (even when wait_position uses integer JSON literals)
            ["cmd tp TestClient 4.5 152 8.0 0 35", 'client wait_position {"pos":[4.5,152,8],"tolerance":0.2}'],
            ["cmd tp TestClient 4. 152 8. 0 35", 'client wait_position {"pos":[4,152,8],"tolerance":0.2}'],
            # Bare integer Y only (Y is never centered by Vec3ArgumentType::Default)
            ["cmd tp TestClient 4.5 152 8.5 0 35", 'client wait_position {"pos":[4.5,152,8.5],"tolerance":0.2}'],
            # Relative and local coordinates
            ["cmd tp TestClient ~0 152 ~0", 'client wait_position {"pos":[0,152,0],"tolerance":0.2}'],
            ["cmd tp TestClient ^0 ^0 ^0", 'client wait_position {"pos":[0,152,0],"tolerance":0.2}'],
            # Inclusive Euclidean boundary: dist == 0.5 == tolerance, and 2-axis dist <= 0.71
            ["cmd tp TestClient 4.5 152 8 0 35", 'client wait_position {"pos":[4.5,152,8],"tolerance":0.5}'],
            ["cmd tp TestClient 4 152 8 0 35", 'client wait_position {"pos":[4,152,8],"tolerance":0.71}'],
            # Target already expects centered destination
            ["cmd tp TestClient 4.5 152 8 0 35", 'client wait_position {"pos":[4.5,152,8.5],"tolerance":0.2}'],
            # Legitimate falling / movement (literal target does not match tp destination)
            ["cmd tp TestClient 4 155 8", 'client wait_position {"pos":[4,152.1,8],"tolerance":0.3}'],
            # Intervening step or client-step advances server state
            ["cmd tp TestClient 4.5 152 8 0 35", "tick 1", 'client wait_position {"pos":[4.5,152,8],"tolerance":0.2}'],
            ["cmd tp TestClient 4.5 152 8 0 35", 'client-step 1 wait_position {"pos":[4.5,152,8],"tolerance":0.2}'],
            # Different entity target
            ["cmd tp Builder 4.5 152 8 0 35", 'client wait_position {"pos":[4.5,152,8],"tolerance":0.2}'],
            # Harness composite commands already emit decimal horizontal coordinates
            ['client teleport {"pos":[4,152,8],"tolerance":0.2}'],
            ['client camera {"pos":[4,152,8],"yaw":0,"pitch":35,"tolerance":0.05}'],
        ]
        for body in allowed_cases:
            with self.subTest(body=body):
                check(["start", "client join", *body, "stop"], "allowed")

    def test_preflight_catches_deterministic_testkit_and_harness_contract_errors(self):
        def bad(lines, pattern):
            with self.assertRaisesRegex(ValueError, pattern):
                port_clients.check_client_actions(lines, "contract")

        bad(["start", "client join", "client join", "stop"], "disconnect required before join")
        bad(["start", "client reconnect", "stop"], "join required before reconnect")
        bad(["start", 'client join {"host":"127.0.0.1"}', "stop"], "join accepts only timeout_ms")
        bad(["start", 'client join {"timeout_ms":0}', "stop"], "timeout_ms must be an integer")
        bad(["start", 'client ping {"token":"secret"}', "stop"], "authentication is managed")
        bad(["start", 'client-step 1 camera {"pos":[0,150,0],"yaw":0,"pitch":0}', "stop"], "client-step cannot be used with camera")
        bad(["start", 'client-step 0 wait_ticks {"ticks":1}', "stop"], "client-step requires 1..10000")
        bad(["start", 'client assert_result {"pointer":"/slot","equals":0}', "stop"], "earlier client action")
        bad(["start", "client join", 'client assert_result {"pointer":"slot","equals":0}', "stop"], "start with '/'")
        bad(["start", "client join", 'client assert_result {"pointer":"/slot"}', "stop"], "requires equals")
        bad(["start", "client join", 'client hotbar_select {"slot":9}', "stop"], "hotbar_select needs integer slot in 0..8")
        bad(["start", "client join", 'client hotbar_select {"slot":true}', "stop"], "hotbar_select needs integer slot in 0..8")
        bad(["start", "client join", 'client wait_ticks {"ticks":-1}', "stop"], "wait_ticks needs integer ticks")
        bad(["start", "client join", 'client camera {"pos":[0,150,0],"yaw":0,"pitch":0,"tolerance":0.2}', "stop"], r"camera tolerance must be in \(0, 0\.1\]")
        bad(["start", "client join", 'client camera {"pos":[0,150,0],"yaw":0,"pitch":95}', "stop"], "pitch in -90..90")
        bad(["start", "client join", 'client slot_drag {"button":2,"slots":[0,1]}', "stop"], "slot_drag needs integer button")
        bad(["start", "client join", 'client slot_drag {"button":0,"slots":[1,1]}', "stop"], "duplicate slot 1")
        bad(["start", "client join", 'client screenshot {"name":"dup"}', 'client screenshot {"name":"dup"}', "stop"], "duplicate screenshot name")
        bad(["start", "client join", 'client use {"phase":"hold"}', 'client use {"phase":"tap"}', "stop"], "mapping already held")
        bad(["start", "client join", 'client use {"phase":"release"}', "stop"], "mapping not held")
        bad(["start", "client join", 'client jump {"sneaking":true}', "stop"], "sneaking requires use or attack")
        bad(["start", "client join", 'client sneak {"phase":"hold"}', 'client bind_key {"mapping":"a","key":"k"}', "stop"], "release held mappings before bind_key")
        bad(["start", "client join", 'client screen_click {"slot":0,"dx":10}', "stop"], "cannot be combined with dx")
        bad(["start", "client join", 'client scroll {"amount":1,"slot":0,"screen_offset":[0,0]}', "stop"], "without slot")
        bad(["start", "client join", 'client assert_landing {"min_rise":0,"max_rise":1}', "stop"], "requires arm_landing")
        bad(["start", "client join", 'client assert_model {"pos":[4.5,152,8.5],"expected":"demo:block"}', "stop"], "3 integer block coordinates")
        bad(["start", "client join", 'client open_screen {"screen":"furnace"}', "stop"], "open_screen needs")
        bad(["start", "client join", 'client type_text {"text":""}', "stop"], "type_text needs")
        bad(["start", "client join", 'client moving_audio {"phase":"arm","id":"demo:s","entity":"bad"}', "stop"], "UUID entity")

        # Valid sequence exercising these contracts passes cleanly.
        port_clients.check_client_actions([
            "start", "client join",
            'client hotbar_select {"slot":0}',
            'client assert_result {"pointer":"/slot","equals":0}',
            'client wait_ticks {"ticks":2}',
            'client camera {"pos":[0.5,150,0.5],"yaw":0,"pitch":35,"tolerance":0.1}',
            'client slot_drag {"button":0,"slots":[0,1,2]}',
            'client screenshot {"name":"shot_1"}',
            'client use {"phase":"hold"}',
            'client use {"phase":"release"}',
            'client use {"sneaking":true}',
            'client arm_landing {"pos":[0.5,150,0.5],"crouching":false}',
            'client landing_trace',
            'client assert_landing {"min_rise":0,"max_rise":1.5}',
            'client assert_model {"pos":[4,152,8],"expected":"demo:block"}',
            'client disconnect', 'restart', 'client reconnect', 'stop',
        ], "valid")

    def test_preflight_handles_unhashable_enums_huge_numbers_and_bad_step_ticks_deterministically(self):
        # Unhashable enum values across every enum-checked field must report deterministically
        # and continue diagnosing later lines instead of raising TypeError.
        enum_cases = [
            ('client move {"direction":[]}', "move direction"),
            ('client move {"direction":{},"phase":[]}', "move phase"),
            ('client slot_click {"mode":{},"slot":0,"button":0}', "unsupported slot_click mode"),
            ('client slot_click {"mode":[],"slot":0,"button":0}', "unsupported slot_click mode"),
            ('client jump {"phase":{}}', "jump phase"),
            ('client open_screen {"screen":[]}', "open_screen needs"),
            ('client screen_key {"key":{}}', "unsupported screen_key key"),
            ('client read_tag {"registry":[],"tag":"minecraft:logs"}', "read_tag needs"),
            ('client predict_interaction {"hand":{}}', "predict_interaction hand"),
            ('client moving_audio {"phase":[]}', "moving_audio phase"),
            ('client assert_render_state_changes {"pos":[0,150,0],"property":[],"ticks":1}', "property 'rotation'"),
        ]
        for line, expected in enum_cases:
            with self.subTest(line=line):
                issues = port_clients.client_action_issues([
                    "start", "client join", line, 'client hotbar_select {"slot":9}', "stop",
                ])
                self.assertTrue(any(ref == "3" and expected in msg for ref, msg in issues), issues)
                self.assertTrue(any(ref == "4" and "hotbar_select" in msg for ref, msg in issues), issues)

        # 400-digit and 5100-digit JSON integers must never raise OverflowError or ValueError
        # and must continue diagnosing later lines.
        huge_400 = "9" * 400
        huge_5100 = "9" * 5100
        for label, line, expected in (
            ("wait_ticks-400", f'client wait_ticks {{"ticks":{huge_400}}}', "wait_ticks needs integer ticks"),
            ("wait_ticks-5100", f'client wait_ticks {{"ticks":{huge_5100}}}', "wait_ticks needs integer ticks"),
            ("wait_ticks-neg-400", f'client wait_ticks {{"ticks":-{huge_400}}}', "wait_ticks needs integer ticks"),
            ("timeout-400", f'client ping {{"timeout_ms":{huge_400}}}', "timeout_ms must be an integer"),
            ("timeout-5100", f'client join {{"timeout_ms":{huge_5100}}}', "timeout_ms must be an integer"),
            ("camera-pos-400", f'client camera {{"pos":[{huge_400},150,0],"yaw":0,"pitch":0}}', "camera pos needs 3 finite numbers"),
            ("wait-pos-tol-400", f'client wait_position {{"pos":[0,150,0],"tolerance":{huge_400}}}', "wait_position tolerance"),
        ):
            with self.subTest(label=label):
                prefix = ["start"] if label == "timeout-5100" else ["start", "client join"]
                bad_line_no = str(len(prefix) + 1)
                next_line_no = str(len(prefix) + 2)
                issues = port_clients.client_action_issues([
                    *prefix, line, 'client hotbar_select {"slot":9}', "stop",
                ])
                self.assertTrue(any(ref == bad_line_no and expected in msg for ref, msg in issues), issues)
                self.assertTrue(any(ref == next_line_no and "hotbar_select" in msg for ref, msg in issues), issues)

        # Unicode digits and oversized client-step tick counts must never raise ValueError,
        # while valid leading zeros are accepted.
        for bad_ticks in ("²", "١", "0", "0000", "10001", "000010001", "9" * 5100, "-1", "+1"):
            with self.subTest(bad_ticks=bad_ticks):
                issues = port_clients.client_action_issues([
                    "start", "client join", f"client-step {bad_ticks} jump {{}}",
                    'client hotbar_select {"slot":9}', "stop",
                ])
                self.assertTrue(any(ref == "3" and "1..10000 server ticks" in msg for ref, msg in issues), issues)
                self.assertTrue(any(ref == "4" and "hotbar_select" in msg for ref, msg in issues), issues)

        port_clients.check_client_actions([
            "start", "client join",
            "client-step 0001 jump {}",
            'client-step 0000010000 wait_ticks {"ticks":1}',
            f'client-step {"0" * 5100}5 wait_ticks {{"ticks":1}}',
            "stop",
        ], "leading-zeros")

    def test_preflight_canonicalizes_builtin_and_key_press_alias_mappings(self):
        aliases = [
            ("move-forward", 'client move {"direction":"forward","phase":"%s"}', "key.forward"),
            ("move-back", 'client move {"direction":"back","phase":"%s"}', "key.back"),
            ("move-left", 'client move {"direction":"left","phase":"%s"}', "key.left"),
            ("move-right", 'client move {"direction":"right","phase":"%s"}', "key.right"),
            ("jump", 'client jump {"phase":"%s"}', "key.jump"),
            ("sneak", 'client sneak {"phase":"%s"}', "key.sneak"),
            ("use", 'client use {"phase":"%s"}', "key.use"),
            ("attack", 'client attack {"phase":"%s"}', "key.attack"),
        ]
        for label, builtin_tpl, mapping in aliases:
            kp = lambda phase, m=mapping: f'client key_press {{"mapping":"{m}","phase":"{phase}"}}'
            # Built-in hold -> key_press release (and key_press hold -> built-in release) both succeed.
            with self.subTest(label=label, direction="builtin-to-key_press"):
                port_clients.check_client_actions(
                    ["start", "client join", builtin_tpl % "hold", kp("release"), "stop"], label)
            with self.subTest(label=label, direction="key_press-to-builtin"):
                port_clients.check_client_actions(
                    ["start", "client join", kp("hold"), builtin_tpl % "release", "stop"], label)
            # Duplicate holds and taps across aliases are rejected in both directions.
            for second in ("hold", "tap"):
                with self.subTest(label=label, conflict=f"builtin-hold-kp-{second}"):
                    with self.assertRaisesRegex(ValueError, "mapping already held"):
                        port_clients.check_client_actions(
                            ["start", "client join", builtin_tpl % "hold", kp(second), "stop"], label)
                with self.subTest(label=label, conflict=f"kp-hold-builtin-{second}"):
                    with self.assertRaisesRegex(ValueError, "mapping already held"):
                        port_clients.check_client_actions(
                            ["start", "client join", kp("hold"), builtin_tpl % second, "stop"], label)
            # Releasing a second time through the alias reports mapping not held.
            with self.subTest(label=label, double_release="builtin-then-kp"):
                with self.assertRaisesRegex(ValueError, "mapping not held"):
                    port_clients.check_client_actions(
                        ["start", "client join", builtin_tpl % "hold", builtin_tpl % "release", kp("release"), "stop"],
                        label)

        # Sneaking tap while sneak is already held (via sneak or key.sneak) is rejected.
        for hold_sneak in ('client sneak {"phase":"hold"}', 'client key_press {"mapping":"key.sneak","phase":"hold"}'):
            with self.subTest(hold_sneak=hold_sneak), self.assertRaisesRegex(ValueError, "sneak mapping not already held"):
                port_clients.check_client_actions(
                    ["start", "client join", hold_sneak, 'client use {"sneaking":true}', "stop"], "sneak-held")

        # Disconnect clears held alias mappings so subsequent hold works and release fails.
        port_clients.check_client_actions([
            "start", "client join",
            'client move {"direction":"forward","phase":"hold"}',
            "client disconnect", "restart", "client reconnect",
            'client key_press {"mapping":"key.forward","phase":"hold"}',
            'client move {"direction":"forward","phase":"release"}',
            "stop",
        ], "disconnect-clears-alias")

    def test_verify_list_scenarios_blocks_bad_actions_before_binaries_and_keeps_valid_cases(self):
        self.package("garden-addon", [])
        (self.tests / "good.txt").write_text(
            "start\nclient join\ncmd give @a garden:leaf\ncmd tp TestClient 4.5 152 8.0 0 35\n"
            'client wait_position {"pos":[4.5,152,8],"tolerance":0.2}\nstop\n')
        (self.tests / "bad-tp.txt").write_text(
            "start\nclient join\ncmd give @a garden:leaf\ncmd tp TestClient 4.5 152 8 0 35\n"
            'client wait_position {"pos":[4.5,152,8],"tolerance":0.2}\nstop\n')
        self.args.scenario = ["good", "bad-tp"]
        self.args.list_scenarios = self.args.json = True
        with patch.object(port_trial, "binaries") as binaries, contextlib.redirect_stdout(io.StringIO()) as log:
            self.assertEqual(port_clients.verify(self.entries, self.args), 1)
            binaries.assert_not_called()
        report = json.loads(log.getvalue())
        by_name = {row["scenario"]: row for row in report["cases"]}
        self.assertEqual(by_name["good"]["status"], "pending")
        self.assertEqual(by_name["bad-tp"]["status"], "blocked")
        self.assertIn("use Z=8.0", by_name["bad-tp"]["reason"])

    def test_pack_screen_needs_its_background_and_atlas_before_launch(self):
        (self.tests / "menu.txt").write_text("# pack-screen: garden:processing\nclient join\nstop\n")
        (self.tests / "plain.txt").write_text("client join\nstop\n")
        kit = self.root / "garden.mmc"
        catalog = dict(processing=dict(texture="textures/gui/background.png",
                                       atlases=dict(sample=dict(texture="textures/gui/slot.png"))))
        with zipfile.ZipFile(kit, "w") as archive:
            archive.writestr("assets/garden/moddedmc/screens.json", json.dumps(catalog))
            archive.writestr("assets/garden/textures/gui/background.png", b"background")
        rows = port_clients.scenes(["menu", "plain"], set())
        port_clients.check_packaged_screens(rows, [kit])
        self.assertEqual([r["status"] for r in rows], ["blocked", "pending"])
        self.assertIn("slot.png", rows[0]["reason"])
        with zipfile.ZipFile(kit, "a") as archive:
            archive.writestr("assets/garden/textures/gui/slot.png", b"slot")
        rows = port_clients.scenes(["menu"], set())
        port_clients.check_packaged_screens(rows, [kit])
        self.assertEqual(rows[0]["status"], "pending")

    def test_missing_json_keeps_harness_parser_location_and_rejects_false_success(self):
        record, stderr = self.root / "report.json", self.root / "stderr.log"
        record.write_bytes(b"")
        stderr.write_text("line 51: regex parse error:\nunsupported look-around\n")
        for code in (1, 0):
            with self.assertRaisesRegex(ValueError, f"exit {code}.*line 51: regex parse error"):
                port_clients.harness_report(record, stderr, code)

    def setUp(self):
        self.root = Path(self.enterContext(tempfile.TemporaryDirectory())).resolve()
        self.enterContext(patch.object(port_actions, "TESTS", self.root))
        self.tests = self.root / "client"
        self.tests.mkdir()
        self.port = self.root / "garden-addon"
        for namespace in ("garden", "minecraft"):
            (self.port / "resources/assets" / namespace).mkdir(parents=True)
        self.jar = self.root / "release.jar"
        with zipfile.ZipFile(self.jar, "w") as jar:
            jar.writestr("tests/client/foreign.txt", "client join\ncmd give @a garden:leaf")
        self.entries = [dict(port=str(self.port), jar=str(self.jar))]
        self.args = argparse.Namespace(scenario=["*"], with_package=[], verify_client=self.root, release_art=False)

    def package(self, name, dependencies):
        with zipfile.ZipFile(self.root / f"{name}.mmc", "w") as mod:
            mod.writestr("mod.json", json.dumps(dict(id=name, dependencies=dependencies)))

    def test_explicit_fresh_stock_keeps_actual_boot_save_and_companion_authority(self):
        trial = self.root / "audio-runs"
        run = trial / "case"
        origin_mods = self.root / "mods"
        origin_mods.mkdir()
        (origin_mods / "sample.mmc").write_bytes(b"real package")
        (run / "server/mods").mkdir(parents=True)
        (run / "server/mods/sample.mmc").write_bytes(b"real package")
        (run / "client").mkdir()
        companion = "a" * 64
        receipt = run / "client/companion-build.json"
        receipt.write_text(json.dumps({"jar_sha256": companion}), encoding="utf-8")
        scene = self.tests / "audio-case.txt"
        scene.write_text("start\nclient join\nrestart\nclient reconnect\nstop\n", encoding="utf-8")
        commands = scene.read_text(encoding="utf-8").splitlines()
        raw = ("INFO moddedmc: loaded sample 1 from mods/sample.mmc\nINFO moddedmc: loaded 1 mods in 1ms\n"
               "Started server; took 0s\nINFO pumpkin_core: Completed save!\n")
        for name in ("console.log", "console-1.log"):
            (run / "server" / name).write_text(raw, encoding="utf-8")
        marker = "[stock-audio] backend=pulse sink=mmc_stock stream=1 game-pid=123 mixer=unmuted-uncorked capture=none\n"
        (run / "launcher.log").write_text(marker, encoding="utf-8")
        report = dict(directory=str(run), scenario=str(scene), status="PASS",
                      artifacts=["launcher.log", "server/console.log", "server/console-1.log",
                                 "client/companion-build.json"],
                      steps=[dict(line=n, step=line, status="PASS") for n, line in enumerate(commands, 1)])
        kit = {"mods_directory": str(origin_mods), "packages": {"sample.mmc": importer_cohort.nb.sha(origin_mods / "sample.mmc")}}
        def verify(expected=companion):
            (run / "report.json").write_text(json.dumps(report), encoding="utf-8")
            return importer_cohort.stock_boots(report, trial, kit, scene, headless_audio="pulse",
                                               companion_sha256=expected)
        self.assertEqual(verify(), 2)
        pf_emi = {"path": str(self.root / "compile-mirror"), "sha256": importer_cohort.PF_EMI_MIRROR_SHA256}
        with self.assertRaisesRegex(ValueError, "did not verify"):
            importer_cohort.stock_boots(report, trial, kit, scene, companion_sha256=companion,
                                        pf_emi_mirror=pf_emi)
        pf_marker = "[stock-runtime] pf-emi-mirror-sha256=" + pf_emi["sha256"] + " files=2\n"
        (run / "launcher.log").write_text(marker + pf_marker, encoding="utf-8")
        self.assertEqual(importer_cohort.stock_boots(report, trial, kit, scene, companion_sha256=companion,
                                                       pf_emi_mirror=pf_emi), 2)
        with self.assertRaisesRegex(ValueError, "different Companion"):
            importer_cohort.stock_boots(report, trial, kit, scene, companion_sha256="b" * 64,
                                        pf_emi_mirror=pf_emi)
        (run / "launcher.log").write_text(marker, encoding="utf-8")
        # The aggregate result and this very case's own launch are distinct.
        batch, = importer_cohort.stock_batch([report], 0, [scene], trial, kit)
        self.assertEqual((batch["status"], batch["verified_package_boots"]), ("passed", 2))
        self.assertEqual(batch["launcher"], str(run / "launcher.log"))
        failed, = importer_cohort.stock_batch([report], 1, [scene], trial, kit)
        self.assertEqual(failed["status"], "failed")
        self.assertNotIn("verified_package_boots", failed)
        prior = trial / "other-case"
        prior.mkdir()
        (prior / "launcher.log").write_text(marker, encoding="utf-8")
        (run / "launcher.log").unlink()
        report["artifacts"].remove("launcher.log")
        (run / "report.json").write_text(json.dumps(report), encoding="utf-8")
        with self.assertRaisesRegex(ValueError, "actual launcher log mismatch"):
            importer_cohort.stock_batch([report], 0, [scene], trial, kit)
        report["artifacts"].insert(0, "launcher.log")
        (run / "launcher.log").write_text(marker, encoding="utf-8")
        with self.assertRaisesRegex(ValueError, "different Companion"):
            verify("b" * 64)
        (run / "server/console-1.log").write_text(raw.replace("Completed save!", "still running"), encoding="utf-8")
        with self.assertRaisesRegex(ValueError, "save completion"):
            verify()
        (run / "server/console-1.log").write_text(raw, encoding="utf-8")
        restart = report["steps"].pop(2)
        with self.assertRaisesRegex(ValueError, "authored boot/stop"):
            verify()
        report["steps"].insert(2, restart)
        (run / "server/console-2.log").write_text(raw, encoding="utf-8")
        report["artifacts"].append("server/console-2.log")
        with self.assertRaisesRegex(ValueError, "per-boot console"):
            verify()

    def test_explicit_headless_audio_plan_and_actual_jvm_marker(self):
        key = "MMC_CLIENT_HEADLESS_AUDIO"
        with patch.dict(os.environ, {}, clear=True):
            self.assertEqual(importer_cohort.stock_headless_audio({}), {})
            self.assertEqual(importer_cohort.stock_headless_audio({"headless_audio": "pulse"}), {key: "pulse"})
            with self.assertRaisesRegex(ValueError, "invalid or ambient"):
                importer_cohort.stock_headless_audio({"headless_audio": "null"})
            with patch.dict(os.environ, {key: "pulse"}):
                with self.assertRaisesRegex(ValueError, "explicit rig mode"):
                    importer_cohort.stock_headless_audio({})
            for env in ({"PULSE_SERVER": "unix:/foreign"}, {"ALSOFT_DRIVERS": "null"},
                        {"MMC_CLIENT_GRADLE_DAEMON": "1"}):
                with patch.dict(os.environ, env), self.assertRaisesRegex(ValueError, "ambient override"):
                    importer_cohort.stock_headless_audio({"headless_audio": "pulse"})
        origin = self.root / "audio-origin"
        (origin / "client").mkdir(parents=True)
        self.assertFalse((origin / "client/ready.json").exists())
        log = origin / "launcher.log"
        marker = "[stock-audio] backend=pulse sink=mmc_stock stream=1 game-pid=123 mixer=unmuted-uncorked capture=none\n"
        for raw in ("", marker.replace("pid=123", "pid=0"), marker.replace("unmuted", "muted"), marker + marker):
            log.write_text(raw, encoding="utf-8")
            with self.assertRaisesRegex(ValueError, "actual JVM software audio stream"):
                importer_cohort.stock_headless_audio_receipt(origin, "pulse")
        log.write_text("normal startup\n" + marker, encoding="utf-8")
        importer_cohort.stock_headless_audio_receipt(origin, "pulse")
        importer_cohort.stock_headless_audio_receipt(origin, "pulse", 123)
        with self.assertRaisesRegex(ValueError, "actual JVM software audio stream"):
            importer_cohort.stock_headless_audio_receipt(origin, "pulse", 124)
        self.assertFalse((origin / "client/ready.json").exists())
        importer_cohort.stock_headless_audio_receipt(origin, None)

    def test_explicit_linux_native_mirror_pin_and_actual_launcher_receipt(self):
        mirror = self.root / "native-mirror"
        mirror.mkdir()
        pin = importer_cohort.LINUX_NATIVE_MIRROR_SHA256
        names = importer_cohort.LINUX_NATIVE_MIRROR_VARS
        rig = {"linux_natives": {"path": str(mirror), "sha256": pin}}
        selected = dict(zip(names, (str(mirror), pin), strict=True))
        with patch.dict(os.environ, {}, clear=True):
            self.assertEqual(importer_cohort.stock_native_mirror({}), {})
            self.assertEqual(importer_cohort.stock_native_mirror(rig), selected)
            for spec in ({"path": str(mirror), "sha256": "0" * 64},
                         {"path": str(mirror) + "/.", "sha256": pin},
                         {"path": "relative", "sha256": pin}):
                with self.subTest(spec=spec), self.assertRaises(ValueError):
                    importer_cohort.stock_native_mirror({"linux_natives": spec})
            with patch.dict(os.environ, selected):
                self.assertEqual(importer_cohort.stock_native_mirror(rig), selected)
                with self.assertRaisesRegex(ValueError, "explicit rig pin"):
                    importer_cohort.stock_native_mirror({})
            with patch.dict(os.environ, {names[0]: str(self.root)}):
                with self.assertRaisesRegex(ValueError, "ambient Linux"):
                    importer_cohort.stock_native_mirror(rig)
        log = self.root / "launcher.log"
        expected = "[stock-runtime] native-mirror-sha256=" + pin + " files=34\n"
        for value in ("", "unrelated\n", expected.replace("files=34", "files=33"),
                      expected + expected.replace(pin, "0" * 64)):
            log.write_text(value, encoding="utf-8")
            with self.assertRaisesRegex(ValueError, "did not verify"):
                importer_cohort.stock_native_mirror_receipt(log, rig["linux_natives"])
        log.write_text("normal startup\n" + expected, encoding="utf-8")
        importer_cohort.stock_native_mirror_receipt(log, rig["linux_natives"])
        importer_cohort.stock_native_mirror_receipt(log, None)

    def test_explicit_pf_emi_compile_mirror_pin_and_actual_launcher_receipt(self):
        mirror = self.root / "pf-emi-mirror"
        mirror.mkdir()
        pin = importer_cohort.PF_EMI_MIRROR_SHA256
        names = importer_cohort.PF_EMI_MIRROR_VARS
        rig = {"pf_emi_mirror": {"path": str(mirror), "sha256": pin}}
        selected = dict(zip(names, (str(mirror), pin), strict=True))
        with patch.dict(os.environ, {}, clear=True):
            self.assertEqual(importer_cohort.stock_pf_emi_mirror({}), {})
            self.assertEqual(importer_cohort.stock_pf_emi_mirror(rig), selected)
            for spec in ({"path": str(mirror), "sha256": "0" * 64},
                         {"path": str(mirror) + "/.", "sha256": pin},
                         {"path": "relative", "sha256": pin}):
                with self.subTest(spec=spec), self.assertRaises(ValueError):
                    importer_cohort.stock_pf_emi_mirror({"pf_emi_mirror": spec})
            with patch.dict(os.environ, selected):
                self.assertEqual(importer_cohort.stock_pf_emi_mirror(rig), selected)
                with self.assertRaisesRegex(ValueError, "explicit rig pin"):
                    importer_cohort.stock_pf_emi_mirror({})
            with patch.dict(os.environ, {names[0]: str(self.root)}):
                with self.assertRaisesRegex(ValueError, "ambient PF-EMI"):
                    importer_cohort.stock_pf_emi_mirror(rig)
        # Preparation must pass the exact same rig pin to the actual ordinary
        # launcher subprocess; no inherited ambient mirror is needed.
        prep_rig = dict(rig, java={"path": "java-fixture"}, pwsh={"sha256": "1" * 64})
        inputs = (None, None, None, None, None, self.root, Path("pwsh-fixture"), "verified-path")
        with (patch.dict(os.environ, {}, clear=True),
              patch.object(importer_cohort.port_stock_inputs, "has_auto_recovery_config", return_value=False),
              patch.object(importer_cohort.port_stock_inputs, "verify_worker"),
              patch.object(importer_cohort, "tracked", return_value=self.root / "prepare.ps1"),
              patch.object(importer_cohort, "verify_pwsh7"),
              patch.object(importer_cohort, "clean"),
              patch.object(importer_cohort.subprocess, "run",
                           return_value=argparse.Namespace(returncode=0, stdout=b"2" * 64)) as run):
            self.assertEqual(importer_cohort.prepare_companion(self.root, "revision", prep_rig, inputs),
                             "2" * 64)
            self.assertEqual({key: run.call_args.kwargs["env"][key] for key in names}, selected)
        log = self.root / "launcher.log"
        expected = "[stock-runtime] pf-emi-mirror-sha256=" + pin + " files=2\n"
        for value in ("", "unrelated\n", expected.replace("files=2", "files=1"),
                      expected + expected.replace(pin, "0" * 64)):
            log.write_text(value, encoding="utf-8")
            with self.assertRaisesRegex(ValueError, "did not verify"):
                importer_cohort.stock_pf_emi_mirror_receipt(log, rig["pf_emi_mirror"])
        log.write_text("normal startup\n" + expected, encoding="utf-8")
        importer_cohort.stock_pf_emi_mirror_receipt(log, rig["pf_emi_mirror"])
        importer_cohort.stock_pf_emi_mirror_receipt(log, None)

    def test_original_minecraft_metadata_must_be_explicit_and_have_both_actual_markers(self):
        pin = importer_cohort.ORIGINAL_MINECRAFT_METADATA_SHA256
        name = importer_cohort.ORIGINAL_MINECRAFT_METADATA_ENV
        home = self.root.resolve()
        info = home / importer_cohort.ORIGINAL_MINECRAFT_METADATA_PATH
        rig = {"gradle_home": str(home), "original_minecraft_metadata_sha256": pin}
        with patch.dict(os.environ, {}, clear=True):
            self.assertEqual(importer_cohort.stock_original_minecraft_metadata({}), {})
            with self.assertRaises(ValueError):
                importer_cohort.stock_original_minecraft_metadata({**rig, "original_minecraft_metadata_sha256": "0"*64})
            with self.assertRaises((OSError, ValueError)):
                importer_cohort.stock_original_minecraft_metadata(rig)
            info.parent.mkdir(parents=True)
            info.write_bytes(b"x"*47944)
            with self.assertRaises(ValueError):
                importer_cohort.stock_original_minecraft_metadata(rig)
            # Do not embed real release bytes in a synthetic fixture. The
            # actual file-path, regular-file, size and pin scope still run.
            with patch.object(importer_cohort.nb, "verify_file", return_value=info) as verify:
                self.assertEqual(importer_cohort.stock_original_minecraft_metadata(rig), {name: pin})
                verify.assert_called_once_with({"path": str(info), "sha256": pin})
            with patch.dict(os.environ, {name: pin}), self.assertRaisesRegex(ValueError, "explicit reviewed rig pin"):
                importer_cohort.stock_original_minecraft_metadata({})
            with patch.dict(os.environ, {name: "0"*64}), self.assertRaisesRegex(ValueError, "ambient"):
                importer_cohort.stock_original_minecraft_metadata(rig)
        prep = {**rig, "java": {"path": "java-fixture"}, "pwsh": {"sha256": "1"*64}}
        inputs = (None, None, None, None, None, home, Path("pwsh-fixture"), "verified-path")
        with (patch.dict(os.environ, {}, clear=True),
              patch.object(importer_cohort.nb, "verify_file", return_value=info),
              patch.object(importer_cohort.port_stock_inputs, "has_auto_recovery_config", return_value=False),
              patch.object(importer_cohort.port_stock_inputs, "verify_worker"),
              patch.object(importer_cohort, "tracked", return_value=home / "prepare.ps1"),
              patch.object(importer_cohort, "verify_pwsh7"),
              patch.object(importer_cohort, "clean"),
              patch.object(importer_cohort.subprocess, "run",
                           return_value=argparse.Namespace(returncode=0, stdout=b"2"*64)) as run):
            self.assertEqual(importer_cohort.prepare_companion(home, "revision", prep, inputs), "2"*64)
            self.assertEqual(run.call_args.kwargs["env"][name], pin)
        log = home / "original-metadata-launcher.log"
        context = "[stock-runtime] original-minecraft-metadata-context-sha256=" + pin + "\n"
        actual = "[stock-runtime] original-minecraft-metadata-sha256=" + pin + "\n"
        for value in ("", context, actual, context + actual.replace(pin, "0"*64),
                      context + actual + context.replace(pin, "0"*64)):
            log.write_text(value, encoding="utf-8")
            with self.assertRaisesRegex(ValueError, "receipt missing or changed"):
                importer_cohort.stock_original_minecraft_metadata_receipt(log, pin)
        log.write_text(context + actual + actual, encoding="utf-8")
        importer_cohort.stock_original_minecraft_metadata_receipt(log, pin)
        importer_cohort.stock_original_minecraft_metadata_receipt(log, None)

    def test_selection_uses_commands_and_explicit_packages_only(self):
        self.package("garden-addon", ["base"])
        self.package("base", [])
        (self.tests / "foreign.txt").write_text("# garden:leaf\nclient join\ncmd give @a old_garden:leaf")
        (self.tests / "plain.txt").write_text("client join\ncmd give @a minecraft:paper")
        (self.tests / "leaf.txt").write_text(
            'client join\nclient assert_item_displays {"model":"garden:leaf","rig":true,"count":1}')
        with self.assertRaisesRegex(ValueError, "base by garden-addon"):
            port_clients.select(self.entries, self.args)
        self.args.with_package = ["base"]
        self.args.scenario = ["*", "leaf"]
        report = port_clients.select(self.entries, self.args)
        self.assertEqual([r["scenario"] for r in report["cases"]], ["leaf"])
        self.assertTrue(report["packaged_only"] and report["cases"][0]["rigs"])
        self.args.scenario = ["plain", "*"]
        self.assertEqual(len(port_clients.select(self.entries, self.args)["cases"]), 2)
        for name in ("../escape", "foreign*", "missing"):
            self.args.scenario = [name]
            with self.assertRaises(ValueError):
                port_clients.select(self.entries, self.args)

    def test_retry_never_adds_a_passive_client_scene_from_an_old_report(self):
        self.package("garden-addon", [])
        (self.tests / "plain.txt").write_text("client join\ncmd give @a minecraft:paper")
        (self.tests / "leaf.txt").write_text("client join\ncmd give @a garden:leaf")
        saved = self.root / "results.json"
        old = dict(status="failed", kind="client", releases=[dict(package="garden-addon")],
                   cases=[dict(scenario="plain", status="failed"), dict(scenario="leaf", status="passed")])
        saved.write_text(json.dumps(old))
        self.args.retry_from = saved
        self.args.list_scenarios = self.args.json = True
        with self.assertRaisesRegex(ValueError, "outside the current selection"):
            port_clients.verify(self.entries, self.args)
        self.args.scenario.append("plain")
        with contextlib.redirect_stdout(io.StringIO()) as log:
            self.assertEqual(port_clients.verify(self.entries, self.args), 0)
        self.assertEqual([r["scenario"] for r in json.loads(log.getvalue())["cases"]], ["plain"])
        old.pop("kind")
        saved.write_text(json.dumps(old))
        with self.assertRaisesRegex(ValueError, "same kind"):
            port_clients.verify(self.entries, self.args)

    def test_named_suites_keep_separate_reports_and_retry_names(self):
        self.package("garden-addon", [])
        for folder in ("", "doors", "shelves"):
            directory = self.tests / folder
            directory.mkdir(exist_ok=True)
            (directory / "open.txt").write_text(f"client join\ncmd give @a garden:{folder or 'leaf'}")
        (self.tests / "doors/plain.txt").write_text("client join\ncmd give @a other:hinge")
        flat = port_clients.select(self.entries, self.args)
        self.assertEqual([r["scenario"] for r in flat["cases"]], ["open"])
        self.args.scenario.extend(["doors/*", "doors/open", "shelves/o*"])
        batch = port_clients.select(self.entries, self.args)
        self.assertEqual([r["scenario"] for r in batch["cases"]], ["open", "doors/open", "shelves/open"])
        trial = self.root / "batch"

        def play(command, *, stdout, **kwargs):
            data = dict(status="PASS", steps=[dict(step="client join", status="PASS")])
            stdout.write(json.dumps(data).encode())
            return argparse.Namespace(returncode=0)

        with patch.object(port_clients.subprocess, "run", side_effect=play) as launch:
            for row in batch["cases"]:
                port_clients.run(row, trial, Path("server"), Path("bot"), self.jar, {}, 25565)
                self.assertEqual(row["status"], "passed", row)
                self.assertIn(self.tests / (row["scenario"] + ".txt"), launch.call_args.args[0])
                self.assertEqual(launch.call_args.kwargs["env"], {"MODDEDMC_TESTKIT_RIGS": "0"})
                self.assertTrue(Path(row["directory"]).is_file())
        self.assertFalse(list(trial.glob("audio-*")))
        self.assertEqual(len({r["directory"] for r in batch["cases"]}), 3)
        saved = self.root / "results.json"
        for row in batch["cases"]:
            row["status"] = "failed" if row["scenario"] == "doors/open" else "passed"
        saved.write_text(json.dumps(dict(batch, status="failed")))
        retry = port_clients.select(self.entries, self.args)
        port_checks.retry_cases(retry, saved)
        self.assertEqual([r["scenario"] for r in retry["cases"]], ["doors/open"])
        for bad in ("doors//open", "doors/../open", "./open", "/open", "*/open", r"doors\open", "c:/open"):
            with self.subTest(bad=bad), self.assertRaisesRegex(ValueError, "expected client scenario"):
                port_clients.scenes([bad], {"garden"})

    def test_direct_warm_reports_are_diagnostic_even_with_green_steps(self):
        self.package("garden-addon", [])
        names = ["warm-a", "warm-b"]
        for name in names:
            (self.tests / f"{name}.txt").write_text("client join\ncmd give @a garden:leaf\nstop\n")
        self.args.scenario = names
        raw = dict(status="PASS", steps=[dict(step="client join", status="PASS"),
                                          dict(step="stop", status="PASS")])
        for code in (0, 7):
            rows = port_clients.select(self.entries, self.args)["cases"]
            trial = self.root / f"warm-{code}"
            def play(command, *, stdout, **kwargs):
                self.assertEqual(command[1], "client-batch")
                self.assertEqual(kwargs["env"], {"MODDEDMC_TESTKIT_RIGS": "0"})
                stdout.write(json.dumps([raw, raw]).encode())
                return argparse.Namespace(returncode=code)
            with patch.object(port_clients.subprocess, "run", side_effect=play):
                port_clients.run_batch(rows, trial, Path("server"), Path("bot"), self.jar, {}, 25565)
            self.assertEqual([row["status"] for row in rows], ["failed", "failed"])
            for row in rows:
                self.assertEqual(row["warm_observation"], dict(qualification="exploratory",
                                                               aggregate_exit=code, reported_status="PASS"))
                self.assertEqual(json.loads((trial / "reports" / (row["scenario"] + ".json")).read_bytes()), raw)
                self.assertIn("fresh equivalence" if code == 0 else "exited with 7", row["first"]["reason"])
                self.assertNotIn("verified_package_boots", row)
            self.assertFalse(list(trial.glob("audio-*")))

    def test_selection_refuses_an_indirect_suite_before_scanning(self):
        outside = self.root / "outside"
        outside.mkdir()
        (outside / "open.txt").write_text("client join\ncmd give @a garden:leaf")
        try:
            (self.tests / "linked").symlink_to(outside, target_is_directory=True)
        except OSError as error:
            self.skipTest(f"directory symlinks unavailable: {error}")
        with self.assertRaisesRegex(ValueError, "linked or indirect"):
            port_clients.scenes(["linked/*"], {"garden"})

    def test_missing_setup_provider_blocks_only_the_dependent_scene_before_launch(self):
        self.package("garden-addon", [])
        self.package("rain-tanks", [])
        self.enterContext(patch.object(port_trial, "ROOT", self.root))
        tank = self.root / "mods/rain-tanks"
        (tank / "resources/assets/raintanks").mkdir(parents=True)
        (tank / "Cargo.toml").write_text('[package]\nname = "rain-tanks"\n')
        (self.tests / "tank.txt").write_text(
            "# Set up both ports\ncmd give @a garden:leaf\ncmd setblock 2 150 0 raintanks:tank[facing=south]\n"
            "client join\ncmd give @a raintanks:bucket 2\n")
        (self.tests / "leaf.txt").write_text(
            "# cmd setblock 1 2 3 raintanks:tank\nclient join\ncmd give @a garden:leaf\n"
            "cmd execute if block 2 150 0 raintanks:tank run say optional\n")
        self.args.list_scenarios = self.args.json = True
        with contextlib.redirect_stdout(io.StringIO()) as log:
            self.assertEqual(port_clients.verify(self.entries, self.args), 1)
        report = json.loads(log.getvalue())
        self.assertEqual(report["counts"], {"pending": 1, "blocked": 1})
        blocked = report["cases"][1]
        self.assertEqual(blocked["missing"], {"rain-tanks": {"line": 3, "resource": "raintanks:tank"}})
        self.assertIn("--with-package rain-tanks", blocked["reason"])
        self.assertNotIn("rain-tanks", report["dependencies"])
        self.args.list_scenarios = False
        self.args.scenario = ["tank"]
        with patch.object(port_trial, "binaries") as binaries, contextlib.redirect_stdout(io.StringIO()):
            self.assertEqual(port_clients.verify(self.entries, self.args), 1)
            binaries.assert_not_called()
        self.args.retry_from, = (self.root / "cache/port-trials").glob("client-*/results.json")
        self.args.list_scenarios = True
        self.args.with_package = ["rain-tanks"]
        with contextlib.redirect_stdout(io.StringIO()) as log:
            self.assertEqual(port_clients.verify(self.entries, self.args), 0)
        self.assertEqual(json.loads(log.getvalue())["cases"][0]["retry_of"]["status"], "blocked")
        self.args.with_package = []
        with zipfile.ZipFile(self.root / "garden-addon.mmc", "a") as bundle:
            bundle.writestr("assets/raintanks/items/tank.json", "{}")
        with contextlib.redirect_stdout(io.StringIO()):
            self.assertEqual(port_clients.verify(self.entries, self.args), 0)

    def test_only_client_bindings_can_name_local_subdirectories(self):
        (self.tests / "doors").mkdir()
        (self.tests / "doors/open.txt").touch()
        row = dict(port=str(self.port), hooks=[dict(owner="demo/Door", method="open()V")])
        rules = self.port / "hook-checks.json"
        for kind, name in (("client", "doors/open"), ("client", "../open"), ("scenarios", "doors/open")):
            rules.write_text(json.dumps({"demo/Door.open()V": {"review": "door", kind: [name]}}))
            if kind == "client" and name == "doors/open":
                port_actions.bind(row)
                self.assertNotIn("stale", row)
            else:
                with self.assertRaisesRegex(ValueError, f"invalid {kind}"):
                    port_actions.bind(row)

    def client_binaries(self):
        self.enterContext(patch.object(port_trial, "ROOT", self.root))
        self.args.bin_dir = self.root / "bin"
        self.args.bin_dir.mkdir()
        self.args.port_number = 25565
        self.args.list_scenarios = False
        self.args.json = True
        for name in ("pack-dev", "moddedmc-bot", "moddedmc-harness"):
            (self.args.bin_dir / (name + (".exe" if os.name == "nt" else ""))).write_bytes(b"stub")
        (self.root / "scripts").mkdir()
        (self.root / "scripts/client.ps1").touch()

    def test_parser_refusal_precedes_workspace_build_and_is_retryable(self):
        self.client_binaries()
        self.args.verify_client = None
        self.args.scenario = ["malformed"]
        fixture = self.tests / "malformed.txt"
        fixture.write_text("start\nclient join\nfreeze\nstop\n")
        self.enterContext(patch.object(port_checks, "workspace_dependencies", return_value={"garden-addon": []}))
        build = self.enterContext(patch.object(port_trial, "build_workspace_mods", side_effect=AssertionError))
        launch = self.enterContext(patch.object(port_clients, "run"))
        error = ValueError(f"stock parser preflight failed: {fixture}: line 3: invalid step 'freeze'\n"
                           "moddedmc-harness run <scenario> | run-all <directory>")
        parse = self.enterContext(patch.object(importer_cohort, "stock_syntax", side_effect=error))
        with contextlib.redirect_stdout(io.StringIO()) as log:
            self.assertEqual(port_clients.verify(self.entries, self.args), 1)
        report = json.loads(log.getvalue())
        self.assertEqual(report["status"], "failed")
        self.assertEqual(report["cases"][0]["status"], "blocked")
        self.assertIn("line 3: invalid step", report["cases"][0]["reason"])
        self.assertNotIn("run-all", report["cases"][0]["reason"])
        server, _ = port_trial.binaries(self.args)
        parse.assert_called_once_with(server.with_name("moddedmc-harness" + server.suffix), [fixture], self.root)
        self.args.retry_from, = (self.root / "cache/port-trials").glob("client-*/results.json")
        fixture.write_text("start\nclient join\nclient assert_model\nstop\n")
        self.args.list_scenarios = True
        with contextlib.redirect_stdout(io.StringIO()) as log:
            self.assertEqual(port_clients.verify(self.entries, self.args), 0)
        self.assertEqual(json.loads(log.getvalue())["cases"][0]["retry_of"],
                         dict(status="blocked", fixture_changed=True))
        parse.assert_called_once()
        build.assert_not_called()
        launch.assert_not_called()

    def test_direct_parser_blocks_only_invalid_cases_and_runs_the_valid_selection(self):
        self.client_binaries()
        self.package("garden-addon", [])
        self.args.scenario = ["first", "second"]
        self.args.warm_client = True
        for name in self.args.scenario:
            (self.tests / f"{name}.txt").write_text("start\nclient join\nclient assert_model\nstop\n")

        def parse(harness, scenes, root):
            if self.tests / "second.txt" in scenes:
                raise ValueError("stock parser preflight failed: line 1: missing fixture")

        def launch(command, *, stdout, **kwargs):
            self.assertEqual(command[1:3], ["client", self.tests / "first.txt"])
            data = dict(status="PASS", steps=[dict(step="client join", status="PASS")])
            stdout.write(json.dumps(data).encode())
            return argparse.Namespace(returncode=0)

        with (patch.object(importer_cohort, "stock_syntax", side_effect=parse),
              patch.object(port_clients.subprocess, "run", side_effect=launch) as play,
              contextlib.redirect_stdout(io.StringIO()) as log):
            self.assertEqual(port_clients.verify(self.entries, self.args), 1)
        play.assert_called_once()
        report = json.loads(log.getvalue())
        self.assertEqual(report["status"], "failed")
        self.assertEqual([r["status"] for r in report["cases"]], ["passed", "blocked"])
        self.assertIn("missing fixture", report["cases"][1]["reason"])

    def test_parser_groups_unchanged_inputs_and_does_not_retry_an_old_harness(self):
        names = ["first", "second", "third"]
        files = [self.tests / f"{name}.txt" for name in names]
        for path in files:
            path.write_text("client join")
        rows = port_clients.scenes(names, set())
        files[1].write_text("client disconnect")
        harness = self.root / "harness"
        with patch.object(importer_cohort, "stock_syntax") as parse:
            port_clients.preflight_syntax(rows, harness)
        parse.assert_called_once_with(harness, [files[0], files[2]], port_trial.ROOT)
        self.assertEqual([row["status"] for row in rows], ["pending", "blocked", "pending"])
        self.assertIn("changed after selection", rows[1]["reason"])
        unsupported = ValueError("stock parser preflight failed: unknown subcommand validate-client")
        with patch.object(importer_cohort, "stock_syntax", side_effect=unsupported) as parse:
            with self.assertRaisesRegex(ValueError, "update .*validate-client"):
                port_clients.preflight_syntax(rows, harness)
            parse.assert_called_once()

    def test_first_failed_step_and_launch_failure_are_distinct(self):
        data = dict(status="PASS", steps=[dict(step="start", status="PASS")])
        self.assertEqual(port_clients.outcome(data, 0)["status"], "failed")
        data["steps"].append(dict(step="client join", status="PASS"))
        self.assertEqual(port_clients.outcome(data, 0)["status"], "passed")
        self.assertIn("exited with 2", port_clients.outcome(data, 2)["first"]["reason"])
        data["steps"].append(dict(step="client assert_item_displays", status="FAIL", line=12, detail="missing rig"))
        data["steps"].append(dict(step="client screenshot", status="NOT_RUN"))
        row = port_clients.outcome(data, 0)
        self.assertEqual((row["steps"], row["total_steps"]), (2, 4))
        self.assertEqual(row["first"]["previous"], "client join")
        self.assertEqual((row["status"], row["first"]["line"], row["first"]["reason"]), ("failed", 12, "missing rig"))
        path = self.root / "results.json"
        path.write_text(json.dumps(dict(kind="client", status="client checks passed", cases=[row])))
        with contextlib.redirect_stdout(io.StringIO()):
            self.assertEqual(port_checks.inspect(path, 1, True), 1)

    def test_console_failure_keeps_actual_feedback_without_changing_qualification(self):
        steps = [dict(step="start", line=3, status="PASS"), dict(step="client join", line=4, status="PASS"),
                 dict(step="cmd data get entity @e[tag=sheep,limit=1] Color", line=134, status="PASS",
                      result=dict(output=["Sheep has the following entity data: 0b"])),
                 dict(step="expect following entity data: 14b$", line=135, status="FAIL",
                      detail="console did not match following entity data: 14b$"),
                 dict(step="cmd say later", status="NOT_RUN", result=dict(output=["Test passed"]))]
        data = dict(status="FAIL", steps=steps)
        for code in (0, 1):
            result = port_clients.outcome(data, code)
            self.assertEqual(result["status"], "failed")
            first = result["first"]
            self.assertEqual(first["console"], dict(boot=1, line=134, output_lines=1))
            self.assertEqual(first["replies"], ["following entity data: 0b"])
            self.assertEqual(first["line"], 135)
        steps[2].update(step="probe execute if entity @e", result=dict(output=["Test failed"]))
        self.assertEqual(port_clients.outcome(data, 1)["first"]["replies"], ["Test failed"])
        steps[2].update(status="FAIL", detail="server rejected command",
                        result=dict(output=["Unknown command", "private argument <--[HERE]"]))
        first = port_clients.outcome(data, 1)["first"]
        self.assertEqual(first["line"], 134)
        self.assertIn("Unknown command", first["replies"])
        self.assertNotIn("private", str(first))

    def test_silent_execute_keeps_prior_readbacks_separate_and_stops_at_actions(self):
        def passed(line, step, *output):
            return dict(step=step, status="PASS", line=line, result=dict(output=list(output)))
        steps = [passed(1, "start"), passed(2, "client join"), passed(3, "client disconnect"),
                 passed(4, "restart # cold boot"), passed(5, "client reconnect"),
                 passed(59, "cmd data get entity TestClient SelectedItemSlot", "TestClient has the following entity data: 0"),
                 passed(60, "expect data: [0-8]$"), passed(61, "cmd time query gametime", "The game time is 58 tick(s)"),
                 passed(62, "expect The game time"), passed(63, "cmd execute if data entity TestClient {SelectedItemSlot:2} run say Offer"),
                 dict(step="expect Offer$", line=64, status="FAIL", detail="console did not match Offer$")]
        data = dict(status="FAIL", steps=steps)
        first = port_clients.outcome(data, 1)["first"]
        self.assertEqual(first["console"], dict(boot=2, line=63, output_lines=0))
        self.assertEqual(first["replies"], ["Earlier entity TestClient SelectedItemSlot: following entity data: 0"])
        self.assertEqual(first["previous"], steps[-2]["step"])
        for command in ("cmd data get entity Other SelectedItemSlot", "cmd data get entity TestClient SelectedItem"):
            replaced = steps.copy()
            replaced[5] = passed(59, command, "Other has the following entity data: 0")
            self.assertNotIn("replies", port_clients.outcome(dict(data, steps=replaced), 1)["first"])
        for boundary in ("restart", "tick 1", "client use", "cmd item replace entity TestClient hotbar.0 with minecraft:stone"):
            steps[6] = passed(60, boundary)
            self.assertNotIn("replies", port_clients.outcome(data, 1)["first"])
        for boundary in ("expect previous", "client use", "restart"):
            steps[-2] = passed(63, boundary, "Test failed")
            self.assertNotIn("console", port_clients.outcome(data, 1)["first"])

    def test_console_output_is_bounded_and_omits_free_text(self):
        command = dict(step="cmd execute if entity @e", line=5, status="PASS", result={})
        failure = dict(step="expect check", line=6, status="FAIL", detail="console did not match check")
        data = dict(status="FAIL", steps=[command, failure])
        for invalid in (None, "Test failed", {"private": "Test failed"}, ["Test failed", 3, {}]):
            command["result"]["output"] = invalid
            self.assertNotIn("console", port_clients.outcome(data, 1)["first"])
        command["result"]["output"] = ["Test passed. Count: " + str(n) for n in range(7)] + [
            "private chat", "Test passed\nprivate", "Bearer private", "private" * 1000,
            'TestClient has the following entity data: {password:"private"}',
            "Bearer private has the following entity data: 1", "https://private has the following entity data: 2"]
        first = port_clients.outcome(data, 1)["first"]
        self.assertEqual(len(first["replies"]), 3)
        self.assertTrue(all(s.startswith("Test passed.") for s in first["replies"]))
        self.assertNotIn("private", str(first))
        for query in ("cmd data get entity TestClient accessToken", "cmd say https://private"):
            first = port_clients.outcome(dict(data, steps=[dict(command, step=query), failure]), 1)["first"]
            self.assertNotIn("previous", first)
            self.assertNotIn("console", first)
        failure.update(step="expect-startup check", detail="current startup console did not match check")
        self.assertNotIn("console", port_clients.outcome(data, 1)["first"])

    def test_prior_context_requires_the_recorded_run_case_and_first_failure(self):
        trial = self.root / "trial"
        run = trial / "run"
        run.mkdir(parents=True)
        path = run / "report.json"
        case = self.tests / "suite" / "cold.txt"
        step = dict(step="expect marker", line=8, status="FAIL", detail="console did not match marker")
        report = dict(status="FAIL", directory=str(run), scenario=str(case), steps=[
            dict(step="probe execute if entity @e", line=7, status="PASS", result=dict(output=["Test failed"])), step])
        first = dict(step=step["step"], line=8, reason=step["detail"])
        raw = json.dumps(report).encode()
        path.write_bytes(raw)
        context = port_clients.prior_context(trial, str(run), case, first)
        self.assertEqual(context["replies"], ["Test failed"])
        self.assertEqual(context["previous"], "probe execute if entity @e")
        self.assertNotIn("status", context)
        self.assertEqual(path.read_bytes(), raw)
        for other in (dict(first, step="expect other"), dict(first, line=9), dict(first, reason="different")):
            self.assertEqual(port_clients.prior_context(trial, str(run), case, other), {})
        self.assertEqual(port_clients.prior_context(trial, str(run), self.tests / "cold.txt", first), {})
        self.assertEqual(port_clients.prior_context(trial / "other", str(run), case, first), {})
        self.assertEqual(port_clients.prior_context(trial, str(run / ".." / "run"), case, first), {})
        for contents in (b"{", json.dumps(dict(report, directory=str(trial))).encode(), b"[]",
                         json.dumps(dict(report, steps=[{}])).encode(), b'{"status":"FAIL","status":"PASS"}'):
            path.write_bytes(contents)
            self.assertEqual(port_clients.prior_context(trial, str(run), case, first), {})
        if os.name != "nt":
            path.unlink()
            other = self.root / "foreign.json"
            other.write_bytes(raw)
            path.symlink_to(other)
            self.assertEqual(port_clients.prior_context(trial, str(run), case, first), {})


    def test_exact_forced_egl_signal_only_on_first_readiness_failure(self):
        trial = self.root / "trial"
        run = trial / "run"
        run.mkdir(parents=True)
        log = run / "launcher.log"
        observed = (
            b"[21:28:05] [Render thread/WARN] (Minecraft) Graphics backend forced to opengl by launch argument, in-game preferred graphics backend setting is ignored\n"
            b"[21:28:05] [Render thread/ERROR] (Minecraft) Failed to create backend OpenGL\n\n"
            b"com.mojang.renderpearl.api.device.BackendCreationException: OpenGL is not supported: Could not load EGL library\n"
        )
        # A separate fallback warning is not the forced OpenGL EGL signal.
        fallback = b"com.mojang.renderpearl.api.device.BackendCreationException: Vulkan loader library is missing\n"
        private = b"unrelated private content\n"
        log.write_bytes(observed + fallback + private)
        step = dict(step="start", status="FAIL", line=8, detail="client readiness deadline exceeded")
        case = self.tests / "suite" / "cold.txt"
        report = dict(directory=str(run), scenario=str(case), status="FAIL", steps=[step])
        first = port_clients.outcome(report, 2, trial)["first"]
        self.assertEqual(first["launcher_signal"], "MissingEGL")
        self.assertNotIn("private", str(first))
        self.assertIsNone(port_clients.launcher_signal(trial, str(run)))
        (run / "report.json").write_text(json.dumps(report))
        self.assertEqual(port_clients.prior_context(trial, str(run), case, first)["launcher_signal"], "MissingEGL")
        # The log marker alone does not make an unrelated assertion or later
        # client disconnect a first-boot graphics failure.
        later = dict(step, step="client entity_bounds", detail="client disconnected before replying")
        self.assertNotIn("launcher_signal", port_clients.outcome(dict(report, steps=[later]), 1, trial)["first"])
        self.assertNotIn("launcher_signal", port_clients.outcome(dict(report, steps=[
            dict(step="client wait_chunks", status="PASS", line=7), step]), 1, trial)["first"])
        for body in (fallback, b"private text Could not load EGL library\n",
                     observed.replace(b"forced to opengl", b"forced to vulkan"),
                     observed.replace(b"BackendCreationException", b"OtherException")):
            log.write_bytes(body)
            self.assertNotIn("launcher_signal", port_clients.outcome(report, 2, trial)["first"])
        log.write_bytes(observed + b"Caused by: java.lang.NoSuchMethodError: private later exception\n")
        self.assertEqual(port_clients.outcome(report, 2, trial)["first"]["launcher_signal"], "NoSuchMethodError")
        log.write_bytes(observed)
        (run / "report.json").unlink()
        self.assertEqual(port_clients.prior_context(trial, str(run), case, first), {})


    def test_exact_narrator_render_failure_requires_retained_native_load_cause(self):
        trial = self.root / "trial"
        run = trial / "run"
        run.mkdir(parents=True)
        log = run / "launcher.log"
        actual = (
            b"[21:53:41] [Render thread/ERROR] (Minecraft) Error while loading the narrator\n\n"
            b"com.mojang.text2speech.Narrator$InitializeException: Failed to load library flite\n"
            b"\tat knot//com.mojang.text2speech.NarratorLinux$FliteLibrary.loadNative(NarratorLinux.java:82)\n"
            b"Caused by: java.lang.UnsatisfiedLinkError: Unable to load library 'flite':\n"
            b"libflite.so: cannot open shared object file: No such file or directory\n"
        )
        log.write_bytes(actual + b"unrelated private content\n")
        step = dict(step="client assert_no_render_errors", line=668, status="FAIL",
                    detail="ASSERTION: Render diagnostics: [ERROR com.mojang.text2speech.Narrator: Error while loading the narrator]")
        paid = dict(step="client wait_chunks", line=12, status="PASS")
        case = self.tests / "suite" / "cold.txt"
        report = dict(directory=str(run), scenario=str(case), status="FAIL", steps=[paid, step])
        first = port_clients.outcome(report, 2, trial)["first"]
        self.assertEqual(first["launcher_signal"], "MissingFlite")
        self.assertNotIn("private", str(first))
        self.assertIsNone(port_clients.launcher_signal(trial, str(run)))
        (run / "report.json").write_text(json.dumps(report))
        self.assertEqual(port_clients.prior_context(trial, str(run), case, first)["launcher_signal"], "MissingFlite")
        success = port_clients.outcome(dict(report, status="PASS", steps=[paid]), 0, trial)
        self.assertEqual(success["status"], "passed")
        self.assertNotIn("first", success)
        for unrelated in (dict(step, step="client entity_bounds"),
                          dict(step, detail=step["detail"][:-1] + ", ERROR other]"),
                          dict(step, detail="client disconnected before replying")):
            self.assertNotIn("launcher_signal", port_clients.outcome(dict(report, steps=[paid, unrelated]), 2, trial)["first"])
        for body in (b"private text libflite.so: cannot open shared object file\n",
                     actual.replace(b"Failed to load library flite", b"other library failure"),
                     actual.replace(b"No such file or directory", b"other failure")):
            log.write_bytes(body)
            self.assertNotIn("launcher_signal", port_clients.outcome(report, 2, trial)["first"])
        log.write_bytes(actual)
        (run / "report.json").unlink()
        self.assertEqual(port_clients.prior_context(trial, str(run), case, first), {})

    def test_disconnect_keeps_only_a_local_exception_category(self):
        trial = self.root / "trial"
        run = trial / "run"
        run.mkdir(parents=True)
        detail = "client disconnected before replying"
        step = dict(step="client entity_bounds", status="FAIL", line=77, detail=detail)
        report = dict(directory=str(run), status="FAIL", steps=[step])
        log = run / "launcher.log"
        log.write_bytes(b"java.lang.OutOfMemoryError\n" + b"x" * 300000 +
                        b"\nCaused by: java.lang.NoSuchMethodError: private content\n")
        row = port_clients.outcome(report, 1, trial)
        self.assertEqual(row["status"], "failed")
        self.assertEqual(row["first"]["reason"], detail)
        self.assertEqual(row["first"]["launcher_signal"], "NoSuchMethodError")
        self.assertNotIn("private content", str(row))
        self.assertIsNone(port_clients.launcher_signal(trial / "other", str(run)))
        self.assertIsNone(port_clients.launcher_signal(trial, str(run / ".." / "run")))
        self.assertEqual(port_clients.prior_context(trial, str(run), self.tests, row["first"]),
                         dict(launcher_signal="NoSuchMethodError"))
        (run / "report.json").write_text(json.dumps(dict(report, scenario="stale")))
        self.assertEqual(port_clients.prior_context(trial, str(run), self.tests, row["first"]), {})
        step["detail"] = "client launcher exited before readiness: exit status: 1"
        self.assertEqual(port_clients.outcome(report, 1, trial)["first"]["launcher_signal"], "NoSuchMethodError")
        step["detail"] = "ASSERTION: bounds did not match"
        self.assertNotIn("launcher_signal", port_clients.outcome(report, 1, trial)["first"])
        if os.name != "nt":
            log.rename(self.root / "outside.log")
            log.symlink_to(self.root / "outside.log")
            self.assertIsNone(port_clients.launcher_signal(trial, str(run)))
