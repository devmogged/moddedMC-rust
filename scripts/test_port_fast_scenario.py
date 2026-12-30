import hashlib
import io
import os
import re
import shutil
import subprocess
from pathlib import Path
import sys
import tempfile
import threading
import time
import unittest
from concurrent.futures import ThreadPoolExecutor
from contextlib import redirect_stdout
from types import SimpleNamespace
from unittest.mock import patch

sys.path.insert(0, str(Path(__file__).resolve().parent))
import fast_scenario
from port_test_fixture import executable_stub
import port_trial


class _TimedReplies:
    """A deterministic console stream; no process, socket or wall-clock wait."""

    def __init__(self):
        self.now = 0.0
        self.lines = []
        self.pending = []

    def clock(self):
        return self.now

    def schedule(self, delay, reply):
        self.pending.append((self.now + delay, reply))
        self.pending.sort()

    def slice_from(self, cursor):
        while self.pending and self.pending[0][0] <= self.now:
            _, reply = self.pending.pop(0)
            self.lines.append(reply)
        return self.lines[cursor:]

    def wait_for_update(self, known_count, timeout):
        if len(self.slice_from(0)) > known_count:
            return len(self.lines)
        deadline = self.now + timeout
        self.now = min(deadline, self.pending[0][0]) if self.pending else deadline
        self.slice_from(0)
        return len(self.lines)


class TestAssertionPolling(unittest.TestCase):
    def test_strict_cadence_does_not_retry_before_150ms_reply(self):
        def first_query(strict):
            stream = _TimedReplies()
            sent = []
            def send(command):
                sent.append((command, stream.now))
                stream.schedule(0.15, "Test passed" if command == "A" else "Test failed")

            pattern = [re.compile(r"^Test passed$")]
            fast_scenario._wait_assertion_window(
                stream, 0, 0.50, pattern, "A", probe_interval_s=0.10,
                strict_proof=strict, send_probe=send,
                server_exited=lambda: False, clock=stream.clock,
            )
            self.assertEqual(stream.slice_from(0), ["Test passed"])
            self.assertAlmostEqual(stream.now, 0.15)
            return stream, sent, send, pattern

        # At the exploratory cadence this latency sends A twice and leaves an
        # unconsumed positive reply; the strict floor avoids that duplicate
        # for this controlled timing. It cannot correlate arbitrary late replies.
        fast, fast_sent, _, _ = first_query(False)
        self.assertEqual([command for command, _ in fast_sent], ["A", "A"])
        fast.wait_for_update(1, 0.20)
        self.assertEqual(fast.slice_from(1), ["Test passed"])

        strict, strict_sent, send, pattern = first_query(True)
        self.assertEqual([command for command, _ in strict_sent], ["A"])
        cursor = 1  # run_scenario consumes through the first matching reply.
        fast_scenario._wait_assertion_window(
            strict, cursor, 0.50, pattern, "B", probe_interval_s=0.10,
            strict_proof=True, send_probe=send,
            server_exited=lambda: False, clock=strict.clock,
        )
        replies = strict.slice_from(cursor)
        self.assertTrue(replies)
        self.assertTrue(all(reply == "Test failed" for reply in replies))
        self.assertFalse(any(pattern[0].search(reply) for reply in replies))
        self.assertAlmostEqual(strict.now, 0.65)

    def test_assertion_window_preserves_match_deadline_and_server_exit(self):
        def never_send(_):
            self.fail("a non-command assertion must not send a probe")

        # Both existing multi-pattern matches are immediately available.
        ready = _TimedReplies()
        ready.schedule(0, "alpha")
        ready.schedule(0, "beta")
        patterns = [re.compile("alpha"), re.compile("beta")]
        fast_scenario._wait_assertion_window(
            ready, 0, 2.0, patterns, None, probe_interval_s=0.10,
            strict_proof=True, send_probe=never_send,
            server_exited=lambda: False, clock=ready.clock,
        )
        self.assertEqual(ready.now, 0.0)

        for dead, deadline in ((True, 0.0), (False, 0.30)):
            with self.subTest(dead=dead):
                empty = _TimedReplies()
                fast_scenario._wait_assertion_window(
                    empty, 0, 0.30, patterns, None, probe_interval_s=0.10,
                    strict_proof=True, send_probe=never_send,
                    server_exited=lambda: dead, clock=empty.clock,
                )
                self.assertAlmostEqual(empty.now, deadline)
                self.assertEqual(empty.slice_from(0), [])

    def test_explicit_slower_strict_probe_interval_is_preserved(self):
        stream = _TimedReplies()
        sent = []
        fast_scenario._wait_assertion_window(
            stream, 0, 0.80, [re.compile("reply")], "query",
            probe_interval_s=0.50, strict_proof=True,
            send_probe=lambda _: sent.append(stream.now),
            server_exited=lambda: False, clock=stream.clock,
        )
        self.assertEqual(sent, [0.0, 0.50])
        self.assertAlmostEqual(stream.now, 0.80)


class TestFastScenario(unittest.TestCase):
    def setUp(self):
        # These existing process/custody tests must always execute, never use
        # a previous exploratory result or fast disposable exit.
        self.enterContext(patch.dict(os.environ, {"MMC_SCENARIO_CACHE": "off", "MMC_FAST_SHUTDOWN": "0"}))

    def test_named_screen_upload_source_requires_exact_reviewed_fixture(self):
        root = Path(self.enterContext(tempfile.TemporaryDirectory())).resolve()
        fixture = root / "tests/fixtures/create-cannon/paid.nbt.hex"
        fixture.parent.mkdir(parents=True)
        data = bytes.fromhex("1f8b010203")
        digest = hashlib.sha256(data).hexdigest()
        fixture.write_text(data.hex() + "\n", encoding="ascii")
        name = fixture.relative_to(root).as_posix()
        scenario = root / "paid.txt"
        command = f"screen-upload {name} {digest}"
        scenario.write_text(f"start frozen\nbotstart owner\nbot {command}\nstop\n", encoding="utf-8")
        with patch.object(fast_scenario, "ROOT", root):
            self.assertEqual(fast_scenario.strict_screen_upload_command(command),
                             "screen-upload paid.nbt 1f8b010203")
            self.assertIn("bot " + command, fast_scenario.read_strict_scenario(scenario)[0])
            with (patch.object(fast_scenario, "strict_screen_upload_command") as upload,
                  patch.object(fast_scenario.subprocess, "Popen") as launch):
                result = fast_scenario.run_scenario(
                    scenario, server_exe=Path(sys.executable), bot_exe=Path(sys.executable),
                    strict_proof=False, no_cache=True, quiet=True,
                    run_dir_override=root / "not-strict")
                self.assertFalse(result.passed)
                self.assertTrue(any("screen-upload requires live strict fast v3" in f for f in result.failures))
                upload.assert_not_called()
                launch.assert_not_called()
            for bad in (f"screen-upload ../paid.nbt.hex {digest}",
                        f"screen-upload {name} {'0' * 64}",
                        f"screen-upload {name} {digest} extra"):
                with self.assertRaises(ValueError):
                    fast_scenario.strict_screen_upload_command(bad)
            fixture.write_bytes(b"\xef\xbb\xbf" + data.hex().encode("ascii") + b"\n")
            with self.assertRaises(UnicodeDecodeError):
                fast_scenario.strict_screen_upload_command(command)
            fixture.write_text("1f8b0102\n", encoding="ascii")
            with self.assertRaisesRegex(ValueError, "digest mismatch"):
                fast_scenario.strict_screen_upload_command(command)
            fixture.write_text("1f8b\n010203\n", encoding="ascii")
            with self.assertRaisesRegex(ValueError, "one-line lowercase hex"):
                fast_scenario.strict_screen_upload_command(command)

    def test_preflight_reports_all_bad_fixtures_and_shared_step_locations(self):
        root = Path(self.enterContext(tempfile.TemporaryDirectory())).resolve()
        helpers = root / "tests/fixtures/scenario-steps"
        helpers.mkdir(parents=True)
        (helpers / "guest.txt").write_text("# shared\nbotselect guest\n")
        a, b = root / "a.txt", root / "b.txt"
        a.write_text("start\nbotstart owner\nsteps guest\nstop\n")
        b.write_text("start\nbot-await 8 ready\nstop\n")
        with patch.object(fast_scenario, "ROOT", root), self.assertRaises(ValueError) as error:
            fast_scenario.validate_scenarios([a, b])
        self.assertIn("scenario-steps/guest.txt:2: botselect guest", str(error.exception))
        self.assertIn("b.txt:2: unknown bot-await", str(error.exception))

    def test_preflight_refuses_literal_item_replace_success_missing_item_name(self):
        root = Path(self.enterContext(tempfile.TemporaryDirectory())).resolve()
        # Four actual first-red transport cases. The ordinary response in each
        # was "Replaced a slot on tester with [Mechanical Belt]".
        cases = (
            ("spout", "await-cmd 30 Replaced a slot on tester$ && item replace entity tester hotbar.0 with "
             "create:belt_connector[minecraft:custom_data={SpoutCustody:970}] 1"),
            ("chain", "await-cmd 30 Replaced a slot on tester$ && item replace entity tester hotbar.0 with "
             "create:belt_connector[minecraft:custom_data={DrainChain:980}] 1"),
            ("depot", "await-cmd 30 Replaced a slot on tester$ && item replace entity tester hotbar.0 with "
             "create:belt_connector[minecraft:custom_data={DrainDepot:990}] 1"),
            ("ground", "await-cmd 30 Replaced a slot on tester$ && item replace entity tester hotbar.0 with "
             "create:belt_connector[minecraft:custom_data={DrainGround:1001}] 1"),
        )

        def write(name, step):
            path = root / (name + ".txt")
            path.write_text("start\nbotstart tester\n" + step + "\nstop\n", encoding="utf-8")
            return path

        for name, line in cases:
            with self.subTest(name=name), self.assertRaisesRegex(
                    ValueError, rf"{name}\.txt:3: item replace entity success includes"):
                fast_scenario.read_strict_scenario(write(name, line))
        _, bad = cases[0]
        with self.assertRaisesRegex(ValueError, "item replace entity success includes"):
            fast_scenario.read_strict_scenario(write("anchored", bad.replace(
                "30 Replaced", "30 ^Replaced")))
        helpers = root / "tests/fixtures/scenario-steps"
        helpers.mkdir(parents=True)
        (helpers / "bad-replace.txt").write_text("# actual reply\n" + bad + "\n", encoding="utf-8")
        with patch.object(fast_scenario, "ROOT", root), self.assertRaisesRegex(
                ValueError, r"scenario-steps/bad-replace\.txt:2: item replace entity success includes"):
            fast_scenario.read_strict_scenario(write("included", "steps bad-replace"))

        # Do not classify unrelated commands, selectors, different literal
        # targets, arbitrary regexes, or valid unanchored/complete matchers.
        variants = (
            bad.replace("tester$", r"tester with \[Mechanical Belt\]$"),
            bad.replace("tester$", "tester"),
            bad.replace("tester$", "other$"),
            bad.replace("tester$", r"tester.*$"),
            bad.replace("entity tester", "entity @s"),
            bad.replace("entity tester", "entity other"),
            bad.partition(" && ")[0] + " && say Replaced a slot on tester",
        )
        for i, line in enumerate(variants):
            with self.subTest(allowed=i):
                steps, _ = fast_scenario.read_strict_scenario(write(f"allowed-{i}", line))
                self.assertIn(line, steps)


    def test_preflight_refuses_observed_three_word_entity_uuid_matchers(self):
        root = Path(self.enterContext(tempfile.TemporaryDirectory())).resolve()
        three = r"following entity data: \[I;\s*-?\d+,\s*-?\d+,\s*-?\d+\]$"
        four = r"following entity data: \[I;\s*-?\d+,\s*-?\d+,\s*-?\d+,\s*-?\d+\]$"
        # Actual Belt R2 Thrower red; Blaze later caught the same direct UUID
        # matcher before admission (not an additional gameplay failure).
        item = ('data get entity @e[type=minecraft:item,limit=1,x=5.5,y=152.1325,z=4.5,'
                'distance=..0.5,nbt={Item:{id:"minecraft:amethyst_shard",count:1,'
                'components:{"minecraft:custom_data":{BeltDrain:8002}}}}] Thrower')
        player = "data get entity tester UUID"
        # Actual current Quark Armor Stand Native line 53 returned four words.
        armor = "data get entity @e[type=minecraft:armor_stand,tag=qbagstand,limit=1] UUID"
        named = "Armor Stand has the " + three
        named_four = "Armor Stand has the " + four

        def check(name, command, pattern=three):
            path = root / (name + ".txt")
            line = f"await-cmd 30 {pattern} && {command}"
            path.write_text("start\nbotstart tester\n" + line + "\nstop\n", encoding="utf-8")
            return fast_scenario.read_strict_scenario(path)

        for name, command, field in (("belt", item, "Thrower"), ("blaze", player, "UUID"),
                                     ("selected-uuid", item.removesuffix("Thrower") + "UUID", "UUID")):
            with self.subTest(name=name), self.assertRaisesRegex(
                    ValueError, rf"{name}\.txt:3: entity {field} needs 4 signed integer UUID IntArray entries"):
                check(name, command)
        for pattern in (named, "^" + named):
            with self.subTest(named=pattern), self.assertRaisesRegex(
                    ValueError, r"armor\.txt:3: entity UUID needs 4 signed integer UUID IntArray entries"):
                check("armor", armor, pattern)
        # The Native batch's independent scalar preflight (including profiles
        # without the strict reader) recognizes the same exact new form.
        from native_batch import check_uuid_assertion
        with self.assertRaisesRegex(ValueError, r"armor\.txt:53: entity UUID needs 4 signed integers, assertion expects 3"):
            check_uuid_assertion(f"await-cmd 30 {named} && {armor}", "armor.txt", 53)
        for query, pattern in ((armor, named_four), (armor.removesuffix(" UUID"), named),
                               (armor + "[0]", named), (armor + " 1", named),
                               (armor, "Armor.* Stand has the " + three)):
            check_uuid_assertion(f"await-cmd 30 {pattern} && {query}", "armor.txt", 53)
        for i, (command, pattern) in enumerate((
                (armor, named_four),
                (armor, "Armor.* Stand has the " + three),
                (armor, r"Armor Stand has the following entity data: \[I;.*\]$"),
                (armor.removesuffix(" UUID"), named),
                (armor.replace("UUID", "Pos"), named),
                (armor + "[0]", named), (armor + " 1", named),
                (item, four), (player, four), (player, r"\[I;.*\]"),
                (player, r"\[I; -?[0-9]+, -?[0-9]+\]"),
                (player.replace("UUID", "Pos"), three),
                (player + "[0]", three), (player + " 1", three),
                (player.replace("tester", "@s"), three),
                (item.replace("minecraft:item", "minecraft:zombie"), three),
                (item.replace("type=minecraft:item,", ""), three),
                ("execute as tester run " + player, three),
                ("data get block 1 2 3 UUID", three),
        )):
            with self.subTest(allowed=i):
                check(f"allowed-{i}", command, pattern)


    def test_preflight_rejects_observed_actorless_initial_sprint_report(self):
        root = Path(self.enterContext(tempfile.TemporaryDirectory())).resolve()
        # Three actual initial setup reds, before any bot could receive the
        # player-only report. The console replied "The game is sprinting".
        cases = (
            ("station", "cmd tick sprint 20t", r"await 45 commands\.tick\.sprint\.report", 7401001),
            ("atlatitan", "cmd tick sprint 35t",
             r"await 150 (?:commands\.tick\.sprint\.report|Sprint completed with )", 952001),
            ("relicheirus", "cmd tick sprint 35t",
             r"await 150 (?:commands\.tick\.sprint\.report|Sprint completed with )", 951001),
        )

        def write(name, lines):
            path = root / (name + ".txt")
            path.write_text("\n".join(("start frozen", *lines, "stop", "")), encoding="utf-8")
            return path

        for name, command, report, receipt in cases:
            completed = rf"await-cmd 45 ^Completed overworld game time {receipt}: [0-9]+ tick\(s\)$ && tick query completed {receipt}"
            with self.subTest(name=name), self.assertRaisesRegex(
                    ValueError, rf"{name}\.txt:3: actorless sprint completion report is player-only"):
                fast_scenario.read_strict_scenario(write(name, (command, report, completed, "botstart tester")))
            # The synchronous ACK is not the completed clock, which remains a
            # separate typed assertion. A connected bot can receive the report.
            for variant, steps in (
                    ("ack", (command, "await 45 ^The game is sprinting$", completed, "botstart tester")),
                    ("online", ("botstart tester", command, report, completed)),
                    ("other-command", ("cmd say commands.tick.sprint.report", report)),
                    ("other-pattern", (command, "await 45 (?:The game is sprinting|Sprint completed with )", completed)),
                    ("other-sprint-form", ("cmd tick query", report)),
                    ("partial-pattern", (command, "await 45 sprint", completed))):
                with self.subTest(name=name, variant=variant):
                    parsed, _ = fast_scenario.read_strict_scenario(write(name + "-" + variant, steps))
                    self.assertEqual(parsed, ["start frozen", *steps, "stop"])

            # A previous bot's name is not a connected player on a new server.
            # The old scope tracked declared names across boots, so this exact
            # cold report accidentally escaped the initial-boot guard.
            cold = ("botstart tester", "bot quit", "stop", "start frozen")
            with self.subTest(name=name, variant="cold-actorless"), self.assertRaisesRegex(
                    ValueError, rf"{name}-cold\.txt:7: actorless sprint completion report is player-only"):
                fast_scenario.read_strict_scenario(write(name + "-cold", (*cold, command, report, completed)))
            for variant, steps in (
                    ("cold-ack", (*cold, command, "await 45 ^The game is sprinting$", completed, "botstart tester")),
                    ("cold-online", (*cold, "botstart tester", command, report, completed))):
                with self.subTest(name=name, variant=variant):
                    parsed, _ = fast_scenario.read_strict_scenario(write(name + "-" + variant, steps))
                    self.assertEqual(parsed, ["start frozen", *steps, "stop"])

        _, command, report, _ = cases[0]
        helpers = root / "tests/fixtures/scenario-steps"
        helpers.mkdir(parents=True)
        (helpers / "bad-sprint.txt").write_text("# actual response\n" + report + "\n", encoding="utf-8")
        with patch.object(fast_scenario, "ROOT", root), self.assertRaisesRegex(
                ValueError, r"scenario-steps/bad-sprint\.txt:2: actorless sprint completion report is player-only"):
            fast_scenario.read_strict_scenario(write("included", (command, "steps bad-sprint")))

    def test_strict_preflight_rejects_impossible_literal_bot_login_names(self):
        root = Path(self.enterContext(tempfile.TemporaryDirectory())).resolve()

        def write(name, actor):
            path = root / (name + ".txt")
            path.write_text(f"start frozen\nbotstart {actor}\nbotselect {actor}\nstop\n", encoding="utf-8")
            return path

        # The actual rejected actor is 17 ASCII bytes; the owner serializer's
        # bound is bytes, not characters. Keep its accepted literal names.
        for actor, size in (("AlwaysStashKeeper", 17), ("é" * 9, 18)):
            with self.subTest(actor=actor), self.assertRaisesRegex(
                    ValueError, rf"bad\.txt:2: botstart name has {size} UTF-8 bytes; Java login requires 1\.\.16"):
                fast_scenario.read_strict_scenario(write("bad", actor))
        for actor in ("AlwaysStashKeep", "ABCDEFGHIJKLMNOP", "é" * 8, "a-b"):
            with self.subTest(actor=actor):
                parsed, _ = fast_scenario.read_strict_scenario(write("valid", actor))
                self.assertEqual(parsed, ["start frozen", f"botstart {actor}", f"botselect {actor}", "stop"])
        for actor in ("two words", "a\x7fb", "a\x80b"):
            with self.subTest(actor=actor), self.assertRaisesRegex(
                    ValueError, r"bad\.txt:2: botstart name contains a space or control character"):
                fast_scenario.read_strict_scenario(write("bad", actor))

        helpers = root / "tests/fixtures/scenario-steps"
        helpers.mkdir(parents=True)
        (helpers / "bad-actor.txt").write_text("# explicit actor\nbotstart AlwaysStashKeeper\n", encoding="utf-8")
        parent = root / "included.txt"
        parent.write_text("start frozen\nsteps bad-actor\nstop\n", encoding="utf-8")
        with patch.object(fast_scenario, "ROOT", root), self.assertRaisesRegex(
                ValueError, r"scenario-steps/bad-actor\.txt:2: botstart name has 17 UTF-8 bytes"):
            fast_scenario.read_strict_scenario(parent)

    def test_native_capsule_uses_same_literal_name_gate_in_source_and_includes(self):
        from native_batch import inspect_inputs, check_literal_botstart_name

        cases = [{"name": "demo"}]
        packages = {"demo.mmc"}
        scene = "tests/scenarios/demo.txt"
        helper = "tests/fixtures/scenario-steps/bad-actor.txt"

        def check(source, extra=None):
            bodies = {scene: source.splitlines(), **(extra or {})}
            inspect_inputs(cases, packages, bodies.__getitem__, lambda *paths: None,
                           profile="importer", infer_seeds=True)

        header = "mods target/mods/demo.mmc\nstart\n"
        with self.assertRaisesRegex(ValueError, r"demo\.txt:3: botstart name has 17 UTF-8 bytes"):
            check(header + "botstart AlwaysStashKeeper\nstop\n")
        with self.assertRaisesRegex(ValueError, r"bad-actor\.txt:2: botstart name has 17 UTF-8 bytes"):
            check(header + "steps bad-actor\nstop\n",
                  {helper: ["# explicit actor", "botstart AlwaysStashKeeper"]})
        check(header + "botstart ABCDEFGHIJKLMNOP\nstop\n")
        check(header + "botstart " + "é" * 8 + "\nstop\n")
        # Legacy quoting is not interpreted as a literal by this shared check.
        for line in ('botstart "AlwaysStashKeeper"', "botstart two words",
                     "cmd say botstart AlwaysStashKeeper"):
            check_literal_botstart_name(line, scene, 3)

    def test_line_stream_wakeup(self):
        stream = fast_scenario.LineStream()
        t0 = time.monotonic()
        th = threading.Thread(target=lambda: (time.sleep(0.03), stream.append("Started server; took 10ms")))
        th.start()
        n = stream.wait_for_update(0, timeout=2.0)
        th.join()
        self.assertEqual(n, 1)
        self.assertLess(time.monotonic() - t0, 0.5)

    def test_write_pumpkin_toml(self):
        with tempfile.TemporaryDirectory() as td:
            rd = Path(td)
            cfg = fast_scenario.write_pumpkin_toml(rd, 25565, seed="42", view_distance=6)
            self.assertIn('address = "127.0.0.1:25565"', cfg.read_text(encoding="utf-8"))
            fast_scenario.write_pumpkin_toml(rd, 31234, compression=True)
            updated = cfg.read_text(encoding="utf-8")
            self.assertIn('address = "127.0.0.1:31234"', updated)
            self.assertIn("enabled = true", updated)

    def test_port_pair_allocation_and_release(self):
        p = fast_scenario.find_free_port_pair()
        self.assertGreater(p, 1024)
        fast_scenario.release_port_pair(p)

    def test_mock_server_scenario(self):
        with tempfile.TemporaryDirectory() as td:
            td_path = Path(td)
            mock_srv = td_path / "mock_server.py"
            mock_srv.write_text(
                "#!/usr/bin/env python3\nimport sys\nprint('Started server; took 5ms', flush=True)\n"
                "for line in sys.stdin:\n    c = line.strip()\n"
                "    if c == 'ping': print('PONG_OK', flush=True)\n"
                "    elif c == 'count': print('Test passed. Count: 19', flush=True)\n"
                "    elif c == 'stop': break\n",
                encoding="utf-8",
            )
            mock_srv = executable_stub(mock_srv)
            scen = td_path / "sample.txt"
            scen.write_text("start\nawait-cmd 3 PONG_OK && ping\nprobe actors count\nexpect \\[probe\\] actors=19$\nreject BAD\nstop\n", encoding="utf-8")
            res = fast_scenario.run_scenario(scen, server_exe=mock_srv, bot_exe=mock_srv, quiet=True)
            self.assertTrue(res.passed, f"Unexpected failures: {res.failures}")
            scen.write_text("start\nawait-cmd 3 PONG_OK && ping\n", encoding="utf-8")
            res = fast_scenario.run_scenario(scen, server_exe=mock_srv, bot_exe=mock_srv, quiet=True)
            self.assertFalse(res.passed)
            self.assertIn("server had no explicit normal stop or expected exit", res.failures)


    def _run_delayed_final_line(self, root, actor, forbidden, *, trailing=True, drain=True, strict=False):
        from unittest import mock

        marker = "TEST_LATE_TAIL_FORBIDDEN" if forbidden else "TEST_LATE_TAIL_CLEAN"
        stub = root / "late_stub.py"
        target_bot = actor == "bot"
        stub.write_text(
            f"#!{sys.executable}\n"
            "import sys\n"
            "is_bot = len(sys.argv) > 1\n"
            f"if not is_bot and {strict!r}:\n"
            "    print('moddedmc: loaded sample 1 from mods/sample.mmc', flush=True)\n"
            "    print('moddedmc: loaded 1 mods in 1ms', flush=True)\n"
            "print('LATE_BOT_READY' if is_bot else 'Started server; took 5ms', flush=True)\n"
            "for line in sys.stdin:\n"
            "    if line.strip() == ('quit' if is_bot else 'stop'):\n"
            f"        if is_bot == {target_bot!r}: print({marker!r}, flush=True)\n"
            "        break\n",
            encoding="utf-8",
        )
        stub.chmod(0o755)
        scenario = root / "late_tail.txt"
        kit = root / "kit"
        if strict:
            kit.mkdir()
            (kit / "sample.mmc").write_bytes(b"strict mock package")
        steps = ["mods target/mods/sample.mmc", "start"] if strict else ["start"]
        if actor == "server" and trailing and drain:
            # The final scan must include a late reader from a previous boot too.
            steps += ["stop", "start"]
        steps += ["botstart probe", "await 3 LATE_BOT_READY"]
        reject = "reject-log TEST_LATE_TAIL_FORBIDDEN"
        if not trailing:
            steps.append(reject)
        steps += ["bot quit", "stop"]
        if trailing:
            steps.append(reject)
        scenario.write_text("\n".join(steps) + "\n", encoding="utf-8")

        # Hold the child process's actual pipe output until the collector joins its
        # readers. Both children exit successfully; the delay models the scheduling
        # race without relying on machine load or a timed guess.
        release = threading.Event()
        entered = threading.Event()
        finished = threading.Event()
        original_append = fast_scenario.LineStream.append
        original_join = threading.Thread.join

        def delayed_append(stream, value):
            if value == marker:
                entered.set()
                if not release.wait(10):
                    raise AssertionError("synthetic delayed reader was not released")
                try:
                    original_append(stream, value)
                finally:
                    finished.set()
                return
            original_append(stream, value)

        def release_on_join(thread, *args, **kwargs):
            release.set()
            return original_join(thread, *args, **kwargs)

        options = dict(server_exe=stub, bot_exe=stub, run_dir_override=root / "run",
                       keep_run_dir=True, no_cache=True, quiet=True, strict_proof=strict)
        if strict:
            options.update(mods_dir=kit, required_mmc_count=1)
        try:
            with (mock.patch.object(fast_scenario.LineStream, "append", delayed_append),
                  mock.patch.dict(os.environ, {"MODDEDMC_PACKAGED_ASSETS_ONLY": "1",
                                               "MODDEDMC_ASSET_JARS": os.pathsep})):
                if drain:
                    with mock.patch.object(threading.Thread, "join", release_on_join):
                        result = fast_scenario.run_scenario(scenario, **options)
                else:
                    with mock.patch.object(fast_scenario, "_FINAL_REJECT_DRAIN_SECONDS", 0.01):
                        result = fast_scenario.run_scenario(scenario, **options)
            self.assertTrue(entered.is_set(), f"{actor} child did not actually emit its delayed line")
            if drain:
                log = Path(result.log_path).read_text(encoding="utf-8")
                count = 2 if actor == "server" and trailing else 1
                self.assertEqual(log.splitlines().count(marker), count)
            return result
        finally:
            release.set()
            if entered.is_set():
                self.assertTrue(finished.wait(2.0), "synthetic reader did not finish")

    @unittest.skipUnless(os.name == "posix", "POSIX executable stub")
    def test_trailing_reject_log_drains_server_and_bot(self):
        for actor in ("server", "bot"):
            for forbidden in (False, True):
                with self.subTest(actor=actor, forbidden=forbidden), tempfile.TemporaryDirectory() as td:
                    result = self._run_delayed_final_line(Path(td), actor, forbidden)
                    if forbidden:
                        self.assertFalse(result.passed, f"{actor} late forbidden tail was accepted")
                        self.assertTrue(any("reject-log matched forbidden line: TEST_LATE_TAIL_FORBIDDEN"
                                            in failure for failure in result.failures), result.failures)
                    else:
                        self.assertTrue(result.passed, result.failures)

    @unittest.skipUnless(os.name == "posix", "POSIX executable stub")
    def test_strict_trailing_reject_log_keeps_actual_boot_stop_and_final_bot_rejection(self):
        for forbidden in (False, True):
            with self.subTest(forbidden=forbidden), tempfile.TemporaryDirectory() as td:
                result = self._run_delayed_final_line(Path(td), "bot", forbidden, strict=True)
                self.assertEqual(result.passed, not forbidden, result.failures)
                log = Path(result.log_path).read_text(encoding="utf-8")
                self.assertEqual(log.count("[scenario] normal-stop exit-code=0"), 1)
                if forbidden:
                    self.assertTrue(any("reject-log matched forbidden line: TEST_LATE_TAIL_FORBIDDEN"
                                        in failure for failure in result.failures), result.failures)

    @unittest.skipUnless(os.name == "posix", "POSIX executable stub")
    def test_nonterminal_reject_log_remains_point_in_time(self):
        with tempfile.TemporaryDirectory() as td:
            result = self._run_delayed_final_line(Path(td), "server", True, trailing=False)
            self.assertTrue(result.passed, result.failures)

    @unittest.skipUnless(os.name == "posix", "POSIX executable stub")
    def test_final_reject_log_fails_closed_if_reader_remains_alive(self):
        with tempfile.TemporaryDirectory() as td:
            result = self._run_delayed_final_line(Path(td), "server", False, drain=False)
            self.assertFalse(result.passed)
            self.assertIn("process output did not drain after exit", result.failures)

    def test_final_reject_cache_only_invalidates_affected_scenarios(self):
        from unittest import mock
        with tempfile.TemporaryDirectory() as td:
            root = Path(td)
            binary = root / "stock"
            binary.write_bytes(b"fixture binary")
            kwargs = dict(
                server_exe=binary, bot_exe=binary, scenario_path=root / "s.txt",
                run_dir=root / "run", seed=None, view_distance=4,
                simulation_distance=None, max_players=None, compression=False,
                required_mmc_count=None,
            )
            for lines, affected in (
                (["start", "stop"], False),
                (["start", "reject-log BAD", "stop"], False),
                (["start", "stop", "reject-log BAD"], True),
                (["start", "stop", "reject-log BAD", "reject-log FAIL"], True),
            ):
                with self.subTest(lines=lines):
                    new = fast_scenario._compute_scenario_cache_key(expanded_lines=lines, **kwargs)
                    # An empty discriminator reproduces the old cache hash exactly.
                    with mock.patch.object(fast_scenario, "_FINAL_REJECT_DRAIN_CACHE", b""):
                        old = fast_scenario._compute_scenario_cache_key(expanded_lines=lines, **kwargs)
                    self.assertEqual(new != old, affected)


    def test_mod_directory_copies_direct_archives_and_rejects_empty_or_owned_source(self):
        with tempfile.TemporaryDirectory() as td:
            root = Path(td)
            run = root / "run"
            source = root / "archives"
            source.mkdir()
            (source / "sample.mmc").write_bytes(b"source archive")
            (source / "ignored.jar").write_bytes(b"not a bulk archive")
            self.assertEqual(fast_scenario._stage_mod_directory(run, source), {"sample.mmc"})
            staged = run / "mods" / "sample.mmc"
            self.assertEqual(staged.read_bytes(), b"source archive")
            self.assertFalse((run / "mods" / "ignored.jar").exists())
            # A bulk copy works independently of subsequent run changes.
            staged.write_bytes(b"run-only mutation")
            self.assertEqual((source / "sample.mmc").read_bytes(), b"source archive")
            # A repeated explicit path that already is the destination must
            # not unlink the only source; bulk cleanup-owned directories fail.
            fast_scenario._stage_mods(run, [staged])
            self.assertEqual(staged.read_bytes(), b"run-only mutation")
            with self.assertRaisesRegex(ValueError, "outside the cleanup-owned run"):
                fast_scenario._stage_mod_directory(run, staged.parent)
            self.assertEqual(staged.read_bytes(), b"run-only mutation")
            empty = root / "empty"
            empty.mkdir()
            (empty / "ignored.jar").write_bytes(b"not a bulk archive")
            if os.name == "posix":
                (empty / ".disabled.mmc").write_bytes(b"hidden, not ordinary bulk input")
            with self.assertRaisesRegex(ValueError, r"No \.mmc archives"):
                fast_scenario._stage_mod_directory(root / "empty-run", empty)
            self.assertFalse((root / "empty-run" / "mods").exists())
            # Ordinary PS preserves existing destination-only packages and
            # accesses direct children, even with a private run nested inside
            # the supplied source directory.
            nested = source / "nested-run"
            (nested / "mods").mkdir(parents=True)
            (nested / "mods/retained.mmc").write_bytes(b"existing destination package")
            fast_scenario._stage_mod_directory(nested, source)
            self.assertEqual((nested / "mods/retained.mmc").read_bytes(), b"existing destination package")
            self.assertEqual((nested / "mods/sample.mmc").read_bytes(), b"source archive")
            shutil.rmtree(nested)
            self.assertEqual((source / "sample.mmc").read_bytes(), b"source archive")

    def test_bulk_visibility_matches_posix_names_and_windows_attributes(self):
        self.assertTrue(fast_scenario._hidden_bulk_entry(".disabled.mmc"))
        self.assertFalse(fast_scenario._hidden_bulk_entry("visible.mmc"))
        self.assertTrue(fast_scenario._hidden_bulk_entry("hidden-on-windows.mmc", 0x2))
        self.assertTrue(fast_scenario._hidden_bulk_entry("system-on-windows.mmc", 0x4))
        self.assertFalse(fast_scenario._hidden_bulk_entry(".dot-but-visible-on-windows.mmc", 0))

    @unittest.skipUnless(os.name == "posix", "symlink creation requires a supported POSIX test")
    def test_mod_directory_source_and_destination_aliases_are_refused(self):
        with tempfile.TemporaryDirectory() as td:
            root = Path(td)
            source = root / "source"
            source.mkdir()
            (source / "sample.mmc").write_bytes(b"source only")
            own = root / "own-run" / "mods"
            own.mkdir(parents=True)
            (own / "saved.mmc").write_bytes(b"run only")
            alias = root / "alias"
            alias.symlink_to(own, target_is_directory=True)
            with self.assertRaisesRegex(ValueError, "outside the cleanup-owned run"):
                fast_scenario._stage_mod_directory(own.parent, alias)
            self.assertEqual((own / "saved.mmc").read_bytes(), b"run only")
            mixed = root / "mixed-source"
            mixed.mkdir()
            (mixed / "nested.mmc").symlink_to(own / "saved.mmc")
            with self.assertRaisesRegex(ValueError, "module source must be outside"):
                fast_scenario._stage_mod_directory(own.parent, mixed)
            self.assertEqual((own / "saved.mmc").read_bytes(), b"run only")

            target = root / "alias-run"
            target.mkdir()
            (target / "mods").symlink_to(source, target_is_directory=True)
            with self.assertRaisesRegex(ValueError, "staged mods directory aliases"):
                fast_scenario._stage_mod_directory(target, source)
            self.assertEqual((source / "sample.mmc").read_bytes(), b"source only")

    def test_mod_directory_names_follow_platform_case_comparison(self):
        if os.path.normcase("sample.mmc") == os.path.normcase("SAMPLE.mmc"):
            self.assertEqual(fast_scenario._mod_archive_key("sample.mmc"),
                             fast_scenario._mod_archive_key("SAMPLE.mmc"))
            return
        with tempfile.TemporaryDirectory() as td:
            root = Path(td)
            source = root / "source"
            source.mkdir()
            for name, mark in (("sample.mmc", b"lower"), ("SAMPLE.mmc", b"upper")):
                (source / name).write_bytes(mark)
            if len(list(source.iterdir())) != 2:
                self.skipTest("filesystem does not distinguish the two names")
            keys = fast_scenario._stage_mod_directory(root / "run", source)
            self.assertEqual(keys, {"sample.mmc", "SAMPLE.mmc"})
            self.assertEqual((root / "run/mods/sample.mmc").read_bytes(), b"lower")
            self.assertEqual((root / "run/mods/SAMPLE.mmc").read_bytes(), b"upper")

    @unittest.skipUnless(os.name == "posix" and shutil.which("pwsh"), "ordinary PowerShell mock needs POSIX and pwsh")
    def test_ordinary_and_fast_mod_directory_staging_match_with_or_without_directives(self):
        repo = fast_scenario.ROOT
        (repo / "run").mkdir(exist_ok=True)
        with tempfile.TemporaryDirectory(prefix="fast-staging-parity-", dir=repo / "run") as td:
            root = Path(td)
            explicit = root / "explicit"
            defaults = root / "defaults"
            explicit.mkdir()
            defaults.mkdir()
            (explicit / "sample.mmc").write_bytes(b"explicit replacement")
            (explicit / "unmentioned.mmc").write_bytes(b"also stages without directive")
            (explicit / "ignored.jar").write_bytes(b"not a bulk mmc")
            (explicit / ".disabled.mmc").write_bytes(b"hidden from ordinary bulk staging")
            (explicit / "upper.MMC").write_bytes(b"mixed-case extension witness")
            (defaults / "sample.mmc").write_bytes(b"old fixture package")
            (defaults / "extra.mmc").write_bytes(b"explicit fixture addition")
            (defaults / "legacy.jar").write_bytes(b"explicit non-mmc fixture")
            stub = root / "mock_server.py"
            stub.write_text(
                "#!/usr/bin/env python3\n"
                "from pathlib import Path\n"
                "import sys\n"
                "files = sorted(p.name for p in Path('mods').iterdir() if p.is_file())\n"
                "mmc = [f for f in files if f.lower().endswith('.mmc')]\n"
                "for name in mmc:\n"
                "    print(f'moddedmc: loaded {Path(name).stem} 1.0 from mods/{name}', flush=True)\n"
                "print(f'moddedmc: loaded {len(mmc)} mods in 1ms', flush=True)\n"
                "print('STAGED:' + ','.join(files), flush=True)\n"
                "print('Started server; took 0ms', flush=True)\n"
                "for line in sys.stdin:\n"
                "    if line.strip() == 'stop': break\n",
                encoding="utf-8",
            )
            os.chmod(stub, 0o755)
            inputs = {"sample.mmc": b"explicit replacement", "unmentioned.mmc": b"also stages without directive"}
            # Ask the actual reference provider which extension casing it
            # treats as *.mmc here; assert normal lower-case and visibility
            # independently, then compare the complete staged set.
            enumerated = subprocess.run(
                ["pwsh", "-NoProfile", "-Command",
                 "Get-ChildItem -LiteralPath $env:MMC_TEST_ARCHIVES -File -Filter '*.mmc' | ForEach-Object { $_.Name }"],
                env=dict(os.environ, MMC_TEST_ARCHIVES=str(explicit)), cwd=repo,
                capture_output=True, text=True, timeout=20,
            )
            self.assertEqual(enumerated.returncode, 0, enumerated.stdout + enumerated.stderr)
            selection = {line.strip() for line in enumerated.stdout.splitlines() if line.strip()}
            self.assertEqual(selection - {"upper.MMC"}, set(inputs))
            if "upper.MMC" in selection:
                inputs["upper.MMC"] = b"mixed-case extension witness"

            def relative(path):
                return path.relative_to(repo).as_posix()

            for mode in ("no-directives", "same-name"):
                with self.subTest(mode=mode):
                    expected = dict(inputs)
                    header = ""
                    if mode == "same-name":
                        expected.update({"extra.mmc": b"explicit fixture addition", "legacy.jar": b"explicit non-mmc fixture"})
                        # Existing and even absent same-name fixture paths
                        # cannot replace a ModDirectory package.
                        named = [relative(defaults / name) for name in ("sample.mmc", "extra.mmc", "legacy.jar")]
                        named.append(relative(root / "missing" / "sample.mmc"))
                        header = "mods " + " ".join(named) + "\n"
                    scenario = root / (mode + ".txt")
                    marker = re.escape("STAGED:" + ",".join(sorted(expected)))
                    scenario.write_text(header + f"start\nawait 5 ^{marker}$\nstop\n", encoding="utf-8")
                    fast_run = root / (mode + "-fast")
                    result = fast_scenario.run_scenario(
                        scenario, server_exe=stub, bot_exe=stub, mods_dir=explicit,
                        mods=[defaults / "sample.mmc"] if mode == "same-name" else None,
                        run_dir_override=fast_run, keep_run_dir=True, quiet=True,
                    )
                    self.assertTrue(result.passed, result.failures)
                    ordinary = root / (mode + "-ordinary")
                    env = dict(os.environ, MODDEDMC_ASSET_JARS=os.pathsep, MMC_SCENARIO_CACHE="off")
                    ps = subprocess.run(
                        ["pwsh", "-NoProfile", "-File", str(repo / "scripts/scenario.ps1"),
                         "-Scenario", str(scenario), "-RunDir", relative(ordinary), "-Exe", str(stub),
                         "-BotExe", str(stub), "-ModsDirectory", str(explicit), "-RequiredMmcCount",
                         str(sum(name.lower().endswith(".mmc") for name in expected)),
                         "-Port", "31981", "-Keep", "-NoCache", "-FailFast"],
                        cwd=repo, env=env, capture_output=True, text=True, timeout=45,
                    )
                    self.assertEqual(ps.returncode, 0, ps.stdout + ps.stderr)
                    for run_dir in (fast_run, ordinary):
                        actual = {path.name: path.read_bytes() for path in (run_dir / "mods").iterdir() if path.is_file()}
                        self.assertEqual(actual, expected)
                        log = (run_dir / "scenario.log").read_text(encoding="utf-8-sig")
                        for name, data in expected.items():
                            digest = hashlib.sha256(data).hexdigest().upper()
                            self.assertIn(f"[mods] SHA256 {digest} {name}", log)
            self.assertEqual((explicit / "sample.mmc").read_bytes(), b"explicit replacement")
            self.assertEqual((defaults / "sample.mmc").read_bytes(), b"old fixture package")
            self.assertEqual((explicit / ".disabled.mmc").read_bytes(), b"hidden from ordinary bulk staging")
            self.assertEqual((explicit / "upper.MMC").read_bytes(), b"mixed-case extension witness")

            hidden = root / "hidden-only"
            hidden.mkdir()
            (hidden / ".disabled.mmc").write_bytes(b"only hidden")
            scenario = root / "hidden-only.txt"
            scenario.write_text("start\nstop\n", encoding="utf-8")
            fast_run = root / "hidden-fast"
            failed = fast_scenario.run_scenario(
                scenario, server_exe=stub, bot_exe=stub, mods_dir=hidden,
                run_dir_override=fast_run, keep_run_dir=True, quiet=True,
            )
            self.assertFalse(failed.passed)
            self.assertTrue(any("No .mmc archives" in failure for failure in failed.failures), failed.failures)
            self.assertNotIn("Started server", (fast_run / "scenario.log").read_text(encoding="utf-8"))
            ordinary = root / "hidden-ordinary"
            ps = subprocess.run(
                ["pwsh", "-NoProfile", "-File", str(repo / "scripts/scenario.ps1"),
                 "-Scenario", str(scenario), "-RunDir", relative(ordinary), "-Exe", str(stub),
                 "-BotExe", str(stub), "-ModsDirectory", str(hidden),
                 "-Port", "31981", "-Keep", "-NoCache", "-FailFast"],
                cwd=repo, env=env, capture_output=True, text=True, timeout=45,
            )
            self.assertNotEqual(ps.returncode, 0, ps.stdout + ps.stderr)
            self.assertIn("No .mmc archives", ps.stdout + ps.stderr)
            self.assertNotIn("Started server", ps.stdout + ps.stderr)
            self.assertEqual((hidden / ".disabled.mmc").read_bytes(), b"only hidden")

    def test_explicit_only_mod_args_and_directives_keep_their_existing_mode(self):
        with tempfile.TemporaryDirectory() as td:
            root = Path(td)
            source = root / "sample.mmc"
            legacy = root / "legacy.jar"
            source.write_bytes(b"direct module")
            legacy.write_bytes(b"direct legacy")
            stub = root / "mock_server.py"
            stub.write_text(
                "#!/usr/bin/env python3\nfrom pathlib import Path\nimport sys\n"
                "print('STAGED:' + ','.join(sorted(p.name for p in Path('mods').iterdir())), flush=True)\n"
                "print('Started server; took 0ms', flush=True)\n"
                "for line in sys.stdin:\n    if line.strip() == 'stop': break\n",
                encoding="utf-8",
            )
            stub = executable_stub(stub)
            recipe = root / "explicit.txt"
            recipe.write_text(f"mods {legacy}\nstart\nawait 5 ^STAGED:legacy\\.jar,sample\\.mmc$\nstop\n", encoding="utf-8")
            run = root / "run"
            result = fast_scenario.run_scenario(
                recipe, server_exe=stub, bot_exe=stub, mods=[source], run_dir_override=run,
                keep_run_dir=True, quiet=True)
            self.assertTrue(result.passed, result.failures)
            self.assertEqual((run / "mods" / source.name).read_bytes(), b"direct module")
            self.assertEqual((run / "mods" / legacy.name).read_bytes(), b"direct legacy")

    def test_exact_repeated_bot_acknowledgements(self):
        cmd = "expect slot 0 minecraft:cookie 1"
        other = "expect riding ravager"
        lines = ["ok: unrelated", "PASS", "[bot] expect inventory", "[bot] did: " + cmd]
        self.assertEqual(fast_scenario.missing_bot_expects([cmd, cmd, other], lines), [cmd, other])
        self.assertEqual(fast_scenario.missing_bot_expects([cmd, other], lines + ["[bot] did: " + other]), [])
        with tempfile.TemporaryDirectory() as td:
            root = Path(td)
            server = root / "server.py"
            server.write_text(
                "#!/usr/bin/env python3\nimport sys\nprint('Started server; took 5ms', flush=True)\n"
                "for line in sys.stdin:\n    if line.strip() == 'stop': break\n", encoding="utf-8")
            bot = root / "bot.py"
            bot.write_text(
                "#!/usr/bin/env python3\nimport sys\nseen = False\n"
                "for line in sys.stdin:\n    cmd = line.strip()\n    if cmd == 'quit': break\n"
                "    if cmd.startswith('expect '):\n"
                "        print('ok: unrelated', flush=True)\n"
                "        if not seen: print('[bot] did: ' + cmd, flush=True)\n"
                "        seen = True\n", encoding="utf-8")
            server, bot = executable_stub(server), executable_stub(bot)
            scenario = root / "repeat.txt"
            scenario.write_text(f"start\nbotstart tester\nbot {cmd}\nbot {cmd}\nbot quit\nstop\n", encoding="utf-8")
            result = fast_scenario.run_scenario(
                scenario, server_exe=server, bot_exe=bot, run_dir_override=root / "run", quiet=True)
            self.assertFalse(result.passed)
            self.assertEqual(result.failures.count("bot expect unacknowledged: " + cmd), 1)

    def test_normal_stop_does_not_accept_crash_or_timeout(self):
        for code, message, timeout in [
            ("import sys; sys.stdin.readline(); sys.exit(7)", "exit 7", 2.0),
            ("import sys,time; sys.stdin.readline(); time.sleep(10)", "before timeout", 0.3),
        ]:
            with self.subTest(message=message), subprocess.Popen(
                [sys.executable, "-c", code], stdin=subprocess.PIPE, text=True
            ) as proc:
                with self.assertRaisesRegex(RuntimeError, message):
                    fast_scenario.stop_process(proc, timeout, normal=True)
                self.assertIsNotNone(proc.poll())
        with subprocess.Popen(
            [sys.executable, "-c", "import sys; sys.stdin.readline()"], stdin=subprocess.PIPE, text=True
        ) as proc:
            self.assertEqual(fast_scenario.stop_process(proc, 2, normal=True), 0)
            with self.assertRaises(RuntimeError):
                fast_scenario.stop_process(proc, 2, normal=True)

    def test_boot_requires_every_actual_package_and_one_summary(self):
        paths = [Path("create.mmc"), Path("createaddition.mmc")]
        first = "moddedmc: loaded create 1 from mods/create.mmc"
        second = "moddedmc: loaded createaddition 1 from mods/createaddition.mmc"
        summary = "moddedmc: loaded 2 mods in 5ms"
        self.assertEqual(fast_scenario.assert_loaded_packages(paths, [first, second, summary], 2), summary)
        for lines in ([first, summary], [first, first, summary], [first, second], [first, second, summary, summary],
                      [first, second, "moddedmc: loaded 1 mods in 5ms"]):
            with self.assertRaises(RuntimeError):
                fast_scenario.assert_loaded_packages(paths, list(lines), 2)
        with self.assertRaises(RuntimeError):
            fast_scenario.assert_loaded_packages(paths, [first, second, summary], 1)
        with tempfile.TemporaryDirectory() as td, patch.dict(os.environ, {
            "MODDEDMC_PACKAGED_ASSETS_ONLY": "1", "MODDEDMC_ASSET_JARS": os.pathsep,
        }):
            root = Path(td)
            package = root / "create.mmc"
            package.write_bytes(b"mock package")
            server = root / "server.py"
            server.write_text(
                "#!/usr/bin/env python3\nimport sys\n"
                "print('moddedmc: loaded create 1 from mods/create.mmc', flush=True)\n"
                "print('moddedmc: loaded 1 mods in 5ms', flush=True)\n"
                "print('Started server; took 5ms', flush=True)\n"
                "for line in sys.stdin:\n    if line.strip() == 'stop': break\n", encoding="utf-8")
            script, server = server, executable_stub(server)
            scenario = root / "two-boots.txt"
            scenario.write_text("start\nstop\nstart\nstop\n", encoding="utf-8")
            result = fast_scenario.run_scenario(
                scenario, server_exe=server, bot_exe=server, mods=[package], strict_proof=True,
                required_mmc_count=1, keep_run_dir=True, run_dir_override=root / "run", quiet=True)
            self.assertTrue(result.passed, result.failures)
            log = Path(result.log_path).read_text(encoding="utf-8")
            self.assertEqual(log.count("[mods] SHA256 "), 2)
            self.assertEqual(log.count("[scenario] normal-stop exit-code=0"), 2)
            result = fast_scenario.run_scenario(
                scenario, server_exe=server, bot_exe=server, mods=[package], strict_proof=True,
                required_mmc_count=2, run_dir_override=root / "bad", quiet=True)
            self.assertFalse(result.passed)
            script.write_text(script.read_text(encoding="utf-8") +
                              "print('moddedmc: create: registration failed', flush=True)\n", encoding="utf-8")
            result = fast_scenario.run_scenario(
                scenario, server_exe=server, bot_exe=server, mods=[package], strict_proof=True,
                required_mmc_count=1, run_dir_override=root / "late", quiet=True)
            self.assertFalse(result.passed)
            self.assertTrue(any("registration failed" in message for message in result.failures))

    def test_failed_boot_preserves_exact_observed_duplicate_registration(self):
        paths = [Path("alexscaves.mmc")]
        generic = "\x1b[2m02:00:19\x1b[0m \x1b[31mERROR\x1b[0m moddedmc: alexscaves failed to register (code 2); its content is disabled"
        observed = "ERROR moddedmc: alexscaves observed duplicate Content.add_block id=alexscaves:geothermal_vent"
        old = "No package load summary this boot"
        exact = ("moddedmc: alexscaves failed to register (code 2); observed duplicate "
                 "Content.add_block id=alexscaves:geothermal_vent; " + old)
        with self.assertRaises(RuntimeError) as failed:
            fast_scenario.assert_loaded_packages(paths, [observed, generic], 1)
        self.assertEqual(str(failed.exception), exact)
        plain = "moddedmc: alexscaves failed to register (code 2); " + old
        for lines in ([generic], [generic, observed], [observed, observed, generic],
                      [observed.replace("alexscaves observed", "create observed"), generic],
                      [observed.replace("geothermal_vent", "x" * 121), generic],
                      [observed.replace("alexscaves:geothermal_vent", "minecraft:stone"), generic]):
            with self.subTest(lines=lines), self.assertRaises(RuntimeError) as failed:
                fast_scenario.assert_loaded_packages(paths, lines, 1)
            self.assertEqual(str(failed.exception), plain)
        self.assertEqual(fast_scenario.registration_boot_failure(old, [observed, generic.replace("code 2", "code 1")]),
                         plain.replace("code 2", "code 1"))
        summary = "moddedmc: loaded 1 mods in 5ms"
        self.assertEqual(fast_scenario.assert_loaded_packages(
            paths, [observed, "moddedmc: loaded alexscaves 1 from mods/alexscaves.mmc", summary], 1), summary)
        longest_id = "alexscaves:" + "x" * 109
        longest_module = "a" * 64
        longest_reason = fast_scenario.registration_boot_failure(old, [
            observed.replace("alexscaves observed", longest_module + " observed").replace(
                "alexscaves:geothermal_vent", longest_id),
            generic.replace("alexscaves failed", longest_module + " failed"),
        ])
        self.assertIn(f"id={longest_id}; {old}", longest_reason)
        self.assertEqual(len(longest_reason), 299)  # fits first_failure's 300-character cap

        with tempfile.TemporaryDirectory() as td, patch.dict(os.environ, {
            "MODDEDMC_PACKAGED_ASSETS_ONLY": "1", "MODDEDMC_ASSET_JARS": os.pathsep,
        }):
            root = Path(td)
            package = root / "alexscaves.mmc"
            package.write_bytes(b"mock package")
            server = root / "server.py"
            stale = observed.replace("geothermal_vent", "older_vent")
            server.write_text(
                "#!/usr/bin/env python3\nimport sys\nfrom pathlib import Path\n"
                "first = not Path('boot-seen').exists()\n"
                "Path('boot-seen').touch()\n"
                "if first:\n"
                f"    print({stale!r}, flush=True)\n"
                "    print('moddedmc: loaded alexscaves 1 from mods/alexscaves.mmc', flush=True)\n"
                "    print('moddedmc: loaded 1 mods in 5ms', flush=True)\n"
                "else:\n"
                f"    print({observed!r}, flush=True)\n"
                f"    print({generic!r}, flush=True)\n"
                "print('Started server; took 5ms', flush=True)\n"
                "for line in sys.stdin:\n    if line.strip() == 'stop': break\n", encoding="utf-8")
            exe = executable_stub(server)
            scenario = root / "registration.txt"
            scenario.write_text("start\nstop\nstart\nstop\n", encoding="utf-8")
            output = io.StringIO()
            with redirect_stdout(output):
                result = fast_scenario.run_scenario(
                    scenario, server_exe=exe, bot_exe=exe, mods=[package], strict_proof=True,
                    required_mmc_count=1, keep_run_dir=True, run_dir_override=root / "run")
            self.assertFalse(result.passed)
            self.assertEqual(result.failures[0], exact)
            self.assertEqual(output.getvalue().count("[scenario] strict-boot loaded-mmc-count=1"), 1)
            raw = Path(result.log_path).read_text(encoding="utf-8")
            self.assertIn(stale, raw)
            self.assertIn(generic, raw)
            self.assertIn(observed, raw)
            self.assertEqual(raw.count("[scenario] normal-stop exit-code=0"), 1)
            # This is the existing first-failure receipt parser, not an extra launch.
            import port_checks
            log = root / "outer.log"
            log.write_text(f"> start\n[FAIL] registration.txt\n  - {exact}\n", encoding="utf-8")
            self.assertEqual(port_checks.first_failure(log, "raw")["reason"], exact)

    def test_explicit_kit_is_fully_staged_without_mods_directive(self):
        with tempfile.TemporaryDirectory() as td, patch.dict(os.environ, {
            "MODDEDMC_PACKAGED_ASSETS_ONLY": "1", "MODDEDMC_ASSET_JARS": os.pathsep,
        }):
            root = Path(td)
            kit = root / "kit"
            kit.mkdir()
            for name in ("create.mmc", "createaddition.mmc"):
                (kit / name).write_bytes(name.encode())
            server = root / "server.py"
            server.write_text(
                "#!/usr/bin/env python3\nimport sys\nfrom pathlib import Path\n"
                "packages = sorted(Path('mods').glob('*.mmc'))\n"
                "for package in packages: print(f'moddedmc: loaded {package.stem} 1 from {package}', flush=True)\n"
                "print(f'moddedmc: loaded {len(packages)} mods in 5ms', flush=True)\n"
                "print('Started server; took 5ms', flush=True)\n"
                "for line in sys.stdin:\n    if line.strip() == 'stop': break\n",
                encoding="utf-8")
            script, server = server, executable_stub(server)
            scenario = root / "selected.txt"
            for i, declaration in enumerate(("", "mods target/mods/create.mmc\n",
                                             "mods target/mods/create.mmc target/mods/createaddition.mmc\n")):
                scenario.write_text(declaration + "start\nstop\n", encoding="utf-8")
                result = fast_scenario.run_scenario(
                    scenario, server_exe=server, bot_exe=server, mods_dir=kit, strict_proof=True, required_mmc_count=2,
                    keep_run_dir=True, run_dir_override=root / f"run-{i}", quiet=True)
                self.assertTrue(result.passed, result.failures)
                log = Path(result.log_path).read_text(encoding="utf-8")
                self.assertEqual(log.count("[mods] SHA256 "), 2)
                self.assertIn("moddedmc: loaded 2 mods in 5ms", log)
            scenario.write_text("mods target/mods/missing.mmc\nstart\nstop\n", encoding="utf-8")
            result = fast_scenario.run_scenario(
                scenario, server_exe=server, bot_exe=server, mods_dir=kit, strict_proof=True, run_dir_override=root / "missing", quiet=True)
            self.assertFalse(result.passed)
            self.assertFalse((root / "missing").exists())
            scenario.write_text("start\nstop\n", encoding="utf-8")
            script.write_text(script.read_text(encoding="utf-8") + "Path('mods/extra.mmc').write_bytes(b'late')\n",
                              encoding="utf-8")
            result = fast_scenario.run_scenario(
                scenario, server_exe=server, bot_exe=server, mods_dir=kit, strict_proof=True, run_dir_override=root / "extra", quiet=True)
            self.assertFalse(result.passed)
            self.assertIn("staged package set or bytes changed during gameplay", result.failures)
            self.assertEqual(sorted(p.name for p in kit.iterdir()), ["create.mmc", "createaddition.mmc"])

    def test_strict_config_destinations_cannot_be_each_others_parent(self):
        with tempfile.TemporaryDirectory() as td:
            root = Path(td).resolve()
            fixtures = root / "tests" / "fixtures"
            fixtures.mkdir(parents=True)
            (fixtures / "first.toml").write_text("first = 1\n", encoding="utf-8")
            (fixtures / "second.toml").write_text("second = 2\n", encoding="utf-8")
            scene = root / "tests" / "scenarios" / "config-paths.txt"
            scene.parent.mkdir()

            def parse(*steps):
                scene.write_text("\n".join(steps) + "\n", encoding="utf-8")
                return fast_scenario.read_strict_scenario(scene)[0]

            def setup(first, second):
                return (f"config-file ../fixtures/first.toml {first}",
                        f"config-file ../fixtures/second.toml {second}", "start", "stop")

            with patch.object(fast_scenario, "ROOT", root):
                for first, second in (("tree", "tree/leaf.toml"), ("tree/leaf.toml", "tree")):
                    with self.subTest(first=first, second=second):
                        with self.assertRaisesRegex(ValueError, "overlapping strict config destinations"):
                            parse(*setup(first, second))
                with self.assertRaisesRegex(ValueError, "invalid strict config staging"):
                    parse(*setup("tree", "tree"))
                for first, second in (("tree/a.toml", "tree/b.toml"), ("tree", "treehouse/leaf.toml")):
                    steps = setup(first, second)
                    self.assertEqual(parse(*steps), list(steps))

                # Preserve the parser's existing platform normcase policy.
                case_steps = setup("Tree", "tree/leaf.toml")
                if os.path.normcase("Tree") == os.path.normcase("tree"):
                    with self.assertRaisesRegex(ValueError, "overlapping strict config destinations"):
                        parse(*case_steps)
                else:
                    self.assertEqual(parse(*case_steps), list(case_steps))

                staged = "config-file ../fixtures/first.toml tree/leaf.toml"
                update = "config-update ../fixtures/second.toml tree/leaf.toml"
                with self.assertRaisesRegex(ValueError, "invalid strict config staging"):
                    parse(staged, "start", "config-update ../fixtures/second.toml tree", "stop")
                self.assertEqual(parse(staged, "start", update, "stop"),
                                 [staged, "start", update, "stop"])

    def test_strict_config_destinations_use_portable_plain_names(self):
        with tempfile.TemporaryDirectory() as td:
            root = Path(td).resolve()
            fixtures = root / "tests" / "fixtures"
            fixtures.mkdir(parents=True)
            fixture = fixtures / "settings.toml"
            fixture.write_text("value = 1\n", encoding="utf-8")
            scene = root / "tests" / "scenarios" / "config-paths.txt"
            scene.parent.mkdir()

            with patch.object(fast_scenario, "ROOT", root):
                for dest in ("CON", "prn.toml", "dir/AuX.json", "nul.txt",
                             "COM1", "dir/com9.toml", "Lpt1.json", "lpt9/file.toml",
                             "settings.", "tree./leaf.toml", "nested/leaf."):
                    with self.subTest(dest=dest):
                        # Neither device names nor ambiguous trailing dots become
                        # actual destination paths in this parser-only fixture.
                        for verb in ("config-file", "config-update"):
                            line = f"{verb} ../fixtures/settings.toml {dest}"
                            setup = [line, "start", "stop"] if verb == "config-file" else [
                                "config-file ../fixtures/settings.toml safe.toml",
                                "start", line, "stop"]
                            scene.write_text("\n".join(setup) + "\n", encoding="utf-8")
                            with self.assertRaisesRegex(ValueError, "unsafe strict config fixture"):
                                fast_scenario.read_strict_scenario(scene)

                for dest in ("com0", "COM10.toml", "lpt0", "LPT10.json",
                             "conifer/v1.2/settings.toml", "ordinary.name.json"):
                    with self.subTest(dest=dest):
                        steps = [f"config-file ../fixtures/settings.toml {dest}", "start",
                                 f"config-update ../fixtures/settings.toml {dest}", "stop"]
                        scene.write_text("\n".join(steps) + "\n", encoding="utf-8")
                        self.assertEqual(fast_scenario.read_strict_scenario(scene)[0], steps)

    def test_authored_defaults_and_unsupported_scenario(self):
        with tempfile.TemporaryDirectory() as td:
            scene = Path(td) / "settings.txt"
            scene.write_text("# ordinary -Seed -42 -ViewDistance 6 -SimulationDistance 8\nstart\nstop\n", encoding="utf-8")
            lines, authored = fast_scenario.read_strict_scenario(scene)
            self.assertEqual(lines, ["start", "stop"])
            self.assertEqual(fast_scenario.resolve_settings(authored, None, "12345", None, None, 4, None), ("-42", 6, 8))
            self.assertEqual(fast_scenario.resolve_settings(authored, "123", "12345", 5, 7, 4, None), ("123", 5, 7))
            self.assertEqual(fast_scenario.resolve_settings({}, None, "12345", None, None, 4, None), ("12345", 4, 4))
            for invalid in ("steps common\nstart\nstop\n", "config-file old.json config.json\nstart\nstop\n",
                            "datapack data test\nstart\nstop\n", "start-crash host_after_transfer_commit\nawait-crash\n",
                            "start\nstart\nstop\n", "start\nmods target/mods/create.mmc\nstop\n", "start\n",
                            "start\nexpect (?<name>dotnet)\nstop\n", "start\nawait-cmd 5 pattern && \nstop\n",
                            "start\nprobe only-name\nstop\n", "start\nwait nan\nstop\n"):
                scene.write_text(invalid, encoding="utf-8")
                with self.assertRaises((OSError, ValueError)):
                    fast_scenario.read_strict_scenario(scene)
                self.assertIsNone(port_trial._translate_fast_cmd(
                    "scenario.ps1", ["-Scenario", scene, "-NoCache"],
                    {"MODDEDMC_PACKAGED_ASSETS_ONLY": "1", "MODDEDMC_ASSET_JARS": os.pathsep}))

    def test_no_shared_explicit_run_directory_or_port(self):
        for flag, value in (("--port", "30000"), ("--run-dir", "/tmp/one")):
            with self.assertRaises(SystemExit):
                fast_scenario.main(["a.txt", "b.txt", "--jobs", "2", flag, value])
        with tempfile.TemporaryDirectory() as td:
            root = Path(td)
            scene = root / "simple.txt"
            scene.write_text("start\nstop\n", encoding="utf-8")
            run = root / "run"
            run.mkdir()
            sentinel = run / "existing"
            sentinel.write_text("keep", encoding="utf-8")
            result = fast_scenario.run_scenario(scene, server_exe=root / "missing", bot_exe=root / "missing",
                                                run_dir_override=run, quiet=True)
            self.assertFalse(result.passed)
            self.assertEqual(sentinel.read_text(encoding="utf-8"), "keep")
        p = fast_scenario.find_free_port_pair()
        try:
            with self.assertRaises(ValueError):
                fast_scenario.claim_explicit_port_pair(p)
        finally:
            fast_scenario.release_port_pair(p)

    def test_exclusive_claim_of_existing_empty_directory(self):
        with tempfile.TemporaryDirectory() as td:
            root = Path(td)
            run = root / "run"
            run.mkdir()
            barrier = threading.Barrier(2)
            claimed = threading.Event()
            loser_finished = threading.Event()

            def worker():
                barrier.wait(timeout=5)
                try:
                    claim = fast_scenario.claim_run_directory(run, "claim")
                except FileExistsError:
                    loser_finished.set()
                    return "denied"
                claimed.set()
                if not loser_finished.wait(timeout=5):
                    raise AssertionError("concurrent caller was not denied")
                claim.release()
                return "owned"

            with ThreadPoolExecutor(max_workers=2) as pool:
                results = [pool.submit(worker), pool.submit(worker)]
                self.assertEqual(sorted(f.result(timeout=7) for f in results), ["denied", "owned"])
            self.assertTrue(claimed.is_set())
            self.assertEqual(list(run.iterdir()), [])
            target = root / "target"
            target.mkdir()
            if os.name == "posix":
                link = root / "link"
                link.symlink_to(target, target_is_directory=True)
                with self.assertRaises(ValueError):
                    fast_scenario.claim_run_directory(link / "child", "claim")
                self.assertFalse((target / "child").exists())

    def test_strict_alias_resolution_and_parallel_log_admission(self):
        with tempfile.TemporaryDirectory() as td:
            path = Path(td).resolve() / "new"
            self.assertEqual(fast_scenario.no_symlink_path(path), path)
            # A resolved-path alias (including a Windows junction) is not necessarily is_symlink().
            self.assertFalse(path.is_symlink())
            with patch.object(Path, "resolve", return_value=path.with_name("other")):
                with self.assertRaisesRegex(ValueError, "aliased path"):
                    fast_scenario.no_symlink_path(path)
        for args in (["--quiet", "first.txt"], ["-j", "2", "first.txt", "second.txt"]):
            with patch.object(fast_scenario, "resolve_binary") as resolve:
                with self.assertRaises(SystemExit) as stopped:
                    fast_scenario.main(["--strict-proof", *args])
                self.assertEqual(stopped.exception.code, 2)
                resolve.assert_not_called()

    def test_shared_package_phase_releases_before_gameplay(self):
        with tempfile.TemporaryDirectory() as td:
            root = Path(td)
            a, b = root / "workspace", root / "generated"
            a.mkdir()
            b.mkdir()
            first_entered, second_ready, second_entered, release_first = [threading.Event() for _ in range(4)]
            calls = []

            def binaries(_):
                second_ready.set()
                return root / "server", root / "bot"

            def assert_held():
                acquired = port_trial._PACKAGE_BUILD_LOCK.acquire(blocking=False)
                if acquired:
                    port_trial._PACKAGE_BUILD_LOCK.release()
                self.assertFalse(acquired)

            def run_script(_shell, script, _params, log, _env):
                if script == "pack-mod.ps1":
                    assert_held()
                    if log.parent == a:
                        first_entered.set()
                        self.assertTrue(release_first.wait(timeout=5))
                    else:
                        second_entered.set()
                    calls.append(log.parent.name)
                else:
                    self.assertTrue(port_trial._PACKAGE_BUILD_LOCK.acquire(blocking=False))
                    port_trial._PACKAGE_BUILD_LOCK.release()
                    calls.append("gameplay")

            def verify(_):
                assert_held()
                calls.append("verify")

            with patch.object(port_trial, "ROOT", root), patch.object(port_trial.shutil, "which", return_value="pwsh"), \
                    patch.object(port_trial, "workspace_ports", return_value={"create": root / "mods" / "create"}), \
                    patch.object(port_trial, "binaries", side_effect=binaries), patch.object(port_trial, "run_script", side_effect=run_script):
                with ThreadPoolExecutor(max_workers=2) as pool:
                    first = pool.submit(port_trial.build_workspace_mods, a, ["create"])
                    self.assertTrue(first_entered.wait(timeout=5))
                    second = pool.submit(port_trial.build_and_run, b, ["probe"], root / "scene.txt",
                                         SimpleNamespace(port_number=30000), [], verify=verify, packaged_assets_only=True)
                    try:
                        self.assertTrue(second_ready.wait(timeout=5))
                        self.assertFalse(second_entered.wait(timeout=0.15))
                    finally:
                        release_first.set()
                    self.assertEqual(first.result(timeout=5), {})
                    second.result(timeout=5)
                self.assertEqual(calls, ["workspace", "generated", "verify", "gameplay"])
                with patch.object(port_trial, "run_script", side_effect=RuntimeError("pack failed")):
                    with self.assertRaisesRegex(RuntimeError, "pack failed"):
                        port_trial.build_and_run(b, ["probe"], root / "scene.txt", SimpleNamespace(port_number=30000), [])
                self.assertTrue(port_trial._PACKAGE_BUILD_LOCK.acquire(blocking=False))
                port_trial._PACKAGE_BUILD_LOCK.release()

    def test_port_trial_fast_translation(self):
        cmd = port_trial._translate_fast_cmd(
            "pack-mod.ps1", ["-Crate", "refinedstorage", "-OutDir", "/tmp/out", "-NoBuild"], {}
        )
        self.assertIsNotNone(cmd)
        self.assertIn("--crate", cmd)
        self.assertIn("--no-build", cmd)
        self.assertIsNone(port_trial._translate_fast_cmd("pack-mod.ps1", ["-Crate", "x"], {"MMC_PORT_USE_PWSH": "1"}))
        with tempfile.TemporaryDirectory() as td:
            scenario = Path(td) / "a.txt"
            scenario.write_text("start\nstop\n", encoding="utf-8")
            kit = Path(td) / "probe-mods"
            kit.mkdir()
            (kit / "sample.mmc").write_bytes(b"sample")
            (kit / "other.mmc").write_bytes(b"other")
            env = {"MODDEDMC_PACKAGED_ASSETS_ONLY": "1", "MODDEDMC_ASSET_JARS": os.pathsep}
            scmd = port_trial._translate_fast_cmd(
                "scenario.ps1", ["-Scenario", scenario, "-Port", "25565", "-RunDir", Path(td) / "run", "-ModsDirectory", kit, "-NoCache", "-FailFast",
                                 "-DefaultSeed", "12345", "-DefaultSimulationDistance", "4", "-RequiredMmcCount", "2"], env
            )
            self.assertIsNotNone(scmd)
            for opt in ("--port", "--run-dir", "--default-seed", "--default-simulation-distance", "--required-mmc-count"):
                self.assertIn(opt, scmd)
            self.assertNotIn("--seed", scmd)
            self.assertIn("--strict-proof", scmd)
            self.assertIn("--no-cache", scmd)
            self.assertEqual(scmd[scmd.index("--mods-dir") + 1], str(kit))
            self.assertEqual(scmd[-1], str(scenario))
            self.assertIsNone(port_trial._translate_fast_cmd("scenario.ps1", ["-Scenario", scenario, "-Fresh"], env))
            self.assertIsNone(port_trial._translate_fast_cmd("scenario.ps1", ["-Scenario", scenario, "-NoCache"], {}))
            self.assertIsNone(port_trial._translate_fast_cmd("scenario.ps1", ["-Scenario", scenario], env))
            self.assertIsNotNone(port_trial._translate_fast_cmd(
                "scenario.ps1", ["-Scenario", scenario], {**env, "MMC_SCENARIO_CACHE": "off"}))
            self.assertIsNone(port_trial._translate_fast_cmd(
                "scenario.ps1", ["-Scenario", scenario, "-NoCache"], {**env, "MMC_PORT_USE_PWSH": "1"}))
            jar = Path(td) / "local.jar"
            jar.write_bytes(b"local fixture")
            self.assertIsNotNone(port_trial._translate_fast_cmd(
                "scenario.ps1", ["-Scenario", scenario, "-NoCache"], {"MODDEDMC_ASSET_JARS": str(jar)}))
            self.assertIsNone(port_trial._translate_fast_cmd(
                "scenario.ps1", ["-Scenario", scenario, "-NoCache"], {"MODDEDMC_ASSET_JARS": str(jar) + os.pathsep}))


class TestFastScenarioCacheAndShutdown(unittest.TestCase):
    def test_content_addressed_cache_hit_skips_second_server_launch(self):
        from unittest import mock
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            counter = root / "runs.txt"
            cache_dir = root / "cache"
            stub = root / "mock_server.py"
            stub.write_text(
                f"#!{sys.executable}\n"
                f"import sys\n"
                f"with open({str(counter)!r}, 'a') as f: f.write('1\\n')\n"
                f"print('Started server; took 0.01s', flush=True)\n"
                f"for line in sys.stdin:\n"
                f"    if line.strip() == 'stop':\n"
                f"        print('All plugins unloaded successfully', flush=True)\n"
                f"        break\n",
                encoding="utf-8",
            )
            stub = executable_stub(stub)
            sc = root / "s.txt"
            sc.write_text("start\nexpect Started server\nstop\n", encoding="utf-8")
            with mock.patch.dict(os.environ, {"MMC_FAST_SCENARIO_CACHE_DIR": str(cache_dir),
                                              "MMC_FAST_SHUTDOWN": "0"}, clear=False):
                os.environ.pop("MMC_SCENARIO_CACHE", None)
                r1 = fast_scenario.run_scenario(sc, server_exe=stub, bot_exe=stub, quiet=True)
                self.assertTrue(r1.passed)
                self.assertEqual(len(counter.read_text().splitlines()), 1)

                r2 = fast_scenario.run_scenario(sc, server_exe=stub, bot_exe=stub, quiet=True)
                self.assertTrue(r2.passed)
                self.assertEqual(len(counter.read_text().splitlines()), 1)

                r3 = fast_scenario.run_scenario(sc, server_exe=stub, bot_exe=stub, quiet=True, no_cache=True)
                self.assertTrue(r3.passed)
                self.assertEqual(len(counter.read_text().splitlines()), 2)

    @unittest.skipUnless(os.name == "posix", "executable mock server uses a POSIX shebang")
    def test_strict_proof_always_runs_and_never_disposes_or_replays_cache(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp).resolve()
            counter = root / "runs.txt"
            finished = root / "finished.txt"
            stub = root / "server"
            stub.write_text(
                f"#!{sys.executable}\n"
                "import os, sys, time\n"
                f"with open({str(counter)!r}, 'a') as f: f.write('1\\n')\n"
                "print('INFO moddedmc: loaded 0 mods in 1ms', flush=True)\n"
                "print('Started server; took 0.01s', flush=True)\n"
                "for line in sys.stdin:\n"
                "    if line.strip() == 'stop':\n"
                "        print('All plugins unloaded successfully', flush=True)\n"
                "        time.sleep(float(os.environ.get('MMC_TEST_STUB_WAIT', '0.5')))\n"
                f"        with open({str(finished)!r}, 'a') as f: f.write('1\\n')\n"
                "        break\n",
                encoding="utf-8",
            )
            stub.chmod(0o755)
            scenario = root / "test.txt"
            scenario.write_text("start\nexpect Started server\nstop\n", encoding="utf-8")
            options = dict(server_exe=stub, bot_exe=stub)
            with patch.dict(os.environ, {"MMC_FAST_SCENARIO_CACHE_DIR": str(root / "cache"),
                                        "MMC_FAST_SHUTDOWN": "0", "MMC_SCENARIO_CACHE": ""}):
                with redirect_stdout(io.StringIO()):
                    first = fast_scenario.run_scenario(scenario, **options)
                self.assertTrue(first.passed)
                self.assertFalse(first.cached or first.disposable)
                with redirect_stdout(io.StringIO()) as cached_log:
                    cached = fast_scenario.run_scenario(scenario, **options)
                self.assertTrue(cached.passed and cached.cached)
                self.assertIn("exploratory cache-hit", cached_log.getvalue())
                self.assertNotIn("  ok:", cached_log.getvalue())
                self.assertNotIn("normal-stop", cached_log.getvalue())
                self.assertEqual(counter.read_text().splitlines(), ["1"])
                with patch.dict(os.environ, {"MMC_FAST_SHUTDOWN": "1"}):
                    with redirect_stdout(io.StringIO()) as strict_log:
                        strict = fast_scenario.run_scenario(scenario, strict_proof=True, **options)
                    self.assertTrue(strict.passed, strict.failures)
                    self.assertFalse(strict.cached or strict.disposable)
                    self.assertIn("[scenario] strict-boot loaded-mmc-count=0", strict_log.getvalue())
                    self.assertIn("[scenario] normal-stop exit-code=0", strict_log.getvalue())
                    self.assertEqual(counter.read_text().splitlines(), ["1", "1"])
                    self.assertEqual(finished.read_text().splitlines(), ["1", "1"])
                    with (patch.dict(os.environ, {"MMC_TEST_STUB_WAIT": "8"}),
                          redirect_stdout(io.StringIO()) as exploratory_log):
                        exploratory = fast_scenario.run_scenario(scenario, no_cache=True, **options)
                    self.assertTrue(exploratory.passed and exploratory.disposable, exploratory.failures)
                    self.assertIn("exploratory disposable-stop", exploratory_log.getvalue())
                    self.assertNotIn("normal-stop", exploratory_log.getvalue())
                    self.assertEqual(counter.read_text().splitlines(), ["1", "1", "1"])
                    self.assertEqual(finished.read_text().splitlines(), ["1", "1"])

    def test_observed_replies_surfaces_moddedmc_errors_and_up_to_six_lines(self):
        lines = [
            "INFO server tick 1",
            "WARN moddedmc: create failed to apply kinetic recipe",
            "Alex has the following entity data: 17",
            "INFO sound packet 1",
            "INFO sound packet 2",
            "INFO sound packet 3",
            "INFO sound packet 4",
            "[bot] error: click rejected",
        ]
        obs = fast_scenario.observed_replies(lines)
        self.assertEqual(len(obs), 6)
        self.assertEqual(obs[0], "[bot] error: click rejected")
        self.assertEqual(obs[1], "WARN moddedmc: create failed to apply kinetic recipe")
        self.assertEqual(obs[2], "Alex has the following entity data: 17")


if __name__ == "__main__":
    unittest.main()
