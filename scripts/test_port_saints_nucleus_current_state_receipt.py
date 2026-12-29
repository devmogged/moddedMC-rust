"""Authored synthetic controller receipts only; no host, bot, world or package."""
import hashlib
import importlib.util
from pathlib import Path
import re
import struct
import unittest

import port_preflight

FIXTURE = Path(__file__).resolve().parents[1] / "tests/fixtures/saints-nucleus-current-state/verify.py"
SPEC = importlib.util.spec_from_file_location("nucleus_current_state_receipt", FIXTURE)
receipt = importlib.util.module_from_spec(SPEC)
SPEC.loader.exec_module(receipt)
PACKAGE_SHA = "a" * 64
OWNER = bytes(range(128, 144))
CLOCKS = [100, 100, 100, 150, 150, 150]


def signed_list(value):
    return "[" + ", ".join(f"{v if v < 128 else v - 256}b" for v in value) + "]"


def player_uuid(value):
    return "tester has the following entity data: [I; " + ", ".join(
        map(str, struct.unpack(">iiii", value))
    ) + "]"


def package_line(raw):
    return (
        "[scenario] packaged-assets-only: 1 complete normal boots, 0 local asset JAR "
        "admission/failure lines, log SHA256=" + hashlib.sha256(raw).hexdigest()
    )


def synthetic_receipt(*, clocks=None, completed=None, a_owners=None, b_owners=None,
                      next_action=320, cooldown=1350):
    """Deliberately authored strings that exercise parsing, never actual evidence."""
    clocks = list(CLOCKS if clocks is None else clocks)
    complete_values = iter(zip(receipt.TOKENS, clocks, strict=True) if completed is None else completed)
    times = iter(clocks)
    owners = {
        receipt.A: iter([OWNER] * 3 if a_owners is None else a_owners),
        receipt.B: iter([OWNER] * 6 if b_owners is None else b_owners),
    }
    trace = []
    raw = []
    for directive in receipt.directives():
        trace.append("> " + directive)
        if directive == "start":
            raw.extend((
                f"[mods] SHA256 {PACKAGE_SHA} saints-dragons.mmc",
                "[scenario] packaged-assets-only=1 boot=1",
                "moddedmc: loaded saints-dragons 0.1.1-preview.1 from mods/saints-dragons.mmc",
                "moddedmc: loaded 1 mods in 1ms",
                "Started server; took 1s",
            ))
            trace.append("  ok: moddedmc: loaded 1 mods in 1ms")
        elif directive == "stop":
            raw.append("[scenario] normal-stop exit-code=0")
        elif directive.startswith("reject-log "):
            trace.append("  ok: none")
        elif directive.startswith("await-cmd "):
            query = directive.split(" && ", 1)[1]
            if " run say " in query:
                reply = "12:34:56 INFO [Server] " + query.rsplit(" ", 1)[1]
            elif query == "data get entity tester UUID":
                reply = player_uuid(OWNER)
            elif query == "time query gametime":
                reply = f"The game time is {next(times)} tick(s)"
            elif query.startswith("tick query completed "):
                token, age = next(complete_values)
                reply = f"Completed overworld game time {token}: {age} tick(s)"
            elif query.endswith(" owner"):
                pos = query.removeprefix("data get block ").removesuffix(" owner")
                reply = pos.replace(" ", ", ") + " has the following block data: " + signed_list(next(owners[pos]))
            elif query.endswith(" next_action"):
                reply = receipt.A.replace(" ", ", ") + f" has the following block data: {next_action}L"
            elif query.endswith(" cooldown_until"):
                reply = receipt.A.replace(" ", ", ") + f" has the following block data: {cooldown}L"
            else:
                if query != "execute if loaded 1024 200 1024 if loaded 1039 200 1039":
                    raise AssertionError(query)
                reply = "Test passed"
            trace.append("  ok: " + reply)
            raw.append(reply)
        elif directive.startswith("await "):
            if "joined as tester" in directive:
                reply = "[bot] joined as tester at Vector3 { x: 0.0, y: 150.0, z: 0.0 }"
            elif "filled" in directive:
                reply = "Successfully filled 256 blocks"
            elif "teleported to" in directive:
                reply = "[bot] teleported to Vector3 { x: 1026.5, y: 200.0, z: 1025.5 }"
            elif "sprint" in directive:
                reply = "[bot] chat: commands.tick.sprint.report"
            elif any(directive.endswith(fence + "$") for fence in receipt.FENCES):
                reply = "[bot] chat: " + directive.rsplit("}", 1)[-1].removesuffix("$")
            else:
                raise AssertionError(directive)
            trace.append("  ok: " + reply)
            raw.append(reply)
    log = ("\n".join(raw) + "\n").encode()
    trace.extend((package_line(log), "all checks passed; log: owned/run/scenario.log"))
    return "\n".join(trace) + "\n", log


def rebind(trace, old, new):
    return trace.replace(package_line(old), package_line(new)), new


class ControllerCurrentStateReceipt(unittest.TestCase):
    def check(self, trace, log):
        return receipt.verify(trace, log, PACKAGE_SHA)

    def test_owned_authored_schema_and_actual_static_preflight(self):
        self.assertEqual(port_preflight.preflight_native_scenario(
            receipt.SCENE, packages=["saints-dragons.mmc"]), [])
        self.assertEqual(self.check(*synthetic_receipt()), (OWNER, 100, 150))

    def test_each_replacement_is_placed_then_replaced_in_frozen_interval(self):
        steps = receipt.directives()
        first_place = steps.index("bot use 1026 199 1024 up")
        second_place = steps.index("bot use 1026 199 1024 up", first_place + 1)
        replacement = f"cmd setblock {receipt.B} saintsdragons:draconic_crucible"
        first_replace = steps.index(replacement)
        second_replace = steps.index(replacement, first_replace + 1)
        first_use = steps.index("bot use-item main")
        second_use = steps.index("bot use-item main", first_use + 1)
        self.assertLess(steps.index("cmd tick freeze"), first_place)
        self.assertLess(first_place, first_replace)
        self.assertLess(first_replace, first_use)
        self.assertLess(first_use, steps.index("cmd tick sprint 50t"))
        self.assertLess(steps.index("cmd tick sprint 50t"), second_place)
        self.assertLess(second_place, second_replace)
        self.assertLess(second_replace, second_use)
        self.assertEqual(steps.count("bot use-item main"), 2)
        self.assertEqual(steps.count(f"cmd data modify block {receipt.B} owner set from block {receipt.A} owner"), 2)
        for name, wave, guard in (("NG_AFTER_START", 0, "before_start"),
                                  ("NG_AFTER_CANCEL", 1, "before_cancel")):
            command = next(s for s in steps if s.endswith("run say " + name))
            self.assertIn(f'if data block {receipt.B} {{wave:{wave}b,spawned:0b,complete:0b,fixture_guard:"{guard}"}}',
                          command)
            for field in ("next_action", "cooldown_until", "effects_start"):
                self.assertIn(f"unless data block {receipt.B} {field}", command)

    def test_identity_and_actual_signed_width(self):
        for values in ({"a_owners": [OWNER, bytes(16), OWNER]},
                       {"b_owners": [OWNER] * 5 + [bytes(16)]}):
            with self.subTest(values=values), self.assertRaisesRegex(ValueError, "owner identity"):
                self.check(*synthetic_receipt(**values))
        trace, log = synthetic_receipt()
        old = signed_list(OWNER)
        new = old.replace("-128b", "128b", 1)
        changed = log.replace(old.encode(), new.encode(), 1)
        with self.assertRaisesRegex(ValueError, "signed owner byte"):
            self.check(*rebind(trace.replace(old, new, 1), log, changed))

    def test_completed_pairs_and_exact_timer_boundaries(self):
        for values in (
            {"completed": [(201, 100), (202, 99), (203, 100), (204, 150), (205, 150), (206, 150)]},
            {"completed": [(201, 100), (201, 100), (203, 100), (204, 150), (205, 150), (206, 150)]},
            {"clocks": [100, 101, 101, 151, 151, 151]},
            {"clocks": [100, 100, 100, 151, 151, 151]},
            {"clocks": [100, 100, 100, 150, 150, 151]},
            {"next_action": 321}, {"cooldown": 1349},
        ):
            with self.subTest(values=values), self.assertRaises(ValueError):
                self.check(*synthetic_receipt(**values))
        trace, log = synthetic_receipt()
        old, new = "Completed overworld game time 203: 100 tick(s)", "Completed overworld game time 203: pending"
        changed = log.replace(old.encode(), new.encode())
        with self.assertRaises(ValueError):
            self.check(*rebind(trace.replace(old, new), log, changed))

    def test_native_conditions_not_bot_quotes_or_missing_raw_receipts(self):
        trace, log = synthetic_receipt()
        marker = "12:34:56 INFO [Server] NG_AFTER_START"
        changed = log.replace((marker + "\n").encode(), b"")
        with self.assertRaisesRegex(ValueError, "absent or out of order"):
            self.check(*rebind(trace, log, changed))
        other = "12:34:56 INFO [Server] NG_BEFORE_CANCEL"
        changed = log.replace(marker.encode(), b"TEMP").replace(other.encode(), marker.encode()).replace(
            b"TEMP", other.encode())
        with self.assertRaises(ValueError):
            self.check(*rebind(trace, log, changed))
        spoof = "[bot] chat: [Server] NG_AFTER_START"
        changed = log.replace(marker.encode(), spoof.encode())
        with self.assertRaises(ValueError):
            self.check(*rebind(trace.replace(marker, spoof), log, changed))
        changed = log.replace(b"[bot] chat: NG_CANCEL_FENCE\n", b"")
        with self.assertRaisesRegex(ValueError, "absent or out of order"):
            self.check(*rebind(trace, log, changed))

    def test_actual_package_digest_epoch_and_drained_terminal_guard(self):
        trace, log = synthetic_receipt()
        for altered in (
            log.replace(PACKAGE_SHA.encode(), b"b" * 64),
            log.replace(b"moddedmc: loaded 1 mods", b"moddedmc: loaded 2 mods"),
            log.replace(b"[scenario] normal-stop exit-code=0", b"[scenario] normal-stop exit-code=1"),
            log + b"[bot] error: after stop\n",
            log + b"[mods] SHA256 " + PACKAGE_SHA.encode() + b" saints-dragons.mmc\n",
        ):
            with self.subTest(altered=altered[-100:]), self.assertRaises(ValueError):
                self.check(*rebind(trace, log, altered))
        with self.assertRaises(ValueError):
            self.check(trace.replace("  ok: none\n", ""), log)
        with self.assertRaises(ValueError):
            self.check(trace.replace(hashlib.sha256(log).hexdigest(), "f" * 64), log)


    def test_implicit_start_receipt_is_bound_to_exact_raw_startup(self):
        trace, log = synthetic_receipt()
        startup = "  ok: moddedmc: loaded 1 mods in 1ms\n"
        self.assertEqual(trace.count(startup), 1)
        for altered in (
            trace.replace(startup, "", 1),
            trace.replace(startup, "  ok: moddedmc: loaded 2 mods in 1ms\n", 1),
            trace.replace(startup, "  ok: moddedmc: loaded 1 mods in 9ms\n", 1),
            trace.replace(startup, startup * 2, 1),
            trace.replace(startup, "", 1).replace("> botstart tester\n", "> botstart tester\n" + startup, 1),
        ):
            with self.subTest(altered=altered[:200]), self.assertRaises(ValueError):
                self.check(altered, log)
        self.check(trace, log)

    def test_current_native_storage_failures_refuse_even_after_zero_exit(self):
        trace, log = synthetic_receipt()
        terminal_directives = [line for line in receipt.directives() if line.startswith("reject-log ")]
        self.assertEqual(terminal_directives, [receipt.directives()[-1]])
        pattern = terminal_directives[0].removeprefix("reject-log ")
        markers = (
            "Failed to save",
            "Failed flushing chunk data",
            "Failed flushing entity data",
            "Failed flushing due regions",
            "Failed syncing idle regions",
            "Failed writing Chunk to disk",
            "Failed writing region file",
            "Failed to join map save task: synthetic error",
            "Failed to join map save task during shutdown: synthetic error",
        )
        stop = b"[scenario] normal-stop exit-code=0"
        for marker in markers:
            with self.subTest(marker=marker):
                line = "12:34:56 ERROR " + marker + ": synthetic error"
                self.assertIsNotNone(re.search(pattern, line, re.IGNORECASE))
                self.assertIsNone(re.search(pattern, line.lower(), re.IGNORECASE))
                self.assertIsNone(receipt.DISK_FAILURE.search(line.lower()))
                raw = line.encode() + b"\n"
                for altered in (log.replace(stop, raw + stop), log + raw):
                    with self.assertRaisesRegex(ValueError, "forbidden native log admission/failure"):
                        self.check(*rebind(trace, log, altered))
        for network in ("Failed to flush packets for client 1: synthetic error",
                        "Failed to flush packet for client 1: synthetic error"):
            with self.subTest(network=network):
                self.assertIsNone(re.search(pattern, network, re.IGNORECASE))
                self.assertIsNone(receipt.DISK_FAILURE.search(network))
                self.assertEqual(self.check(*rebind(trace, log, log + network.encode() + b"\n")),
                                 (OWNER, 100, 150))

    def test_exact_directives_do_not_allow_mutation_shortcuts(self):
        trace, log = synthetic_receipt()
        for altered in (
            trace.replace("cmd tick sprint 50t", "cmd tick sprint 40t"),
            trace.replace('fixture_guard:"before_start"', 'fixture_guard:"different"', 1),
            trace.replace("> bot use-item main\n", "", 1),
            trace.replace("> stop\n", ""),
        ):
            with self.assertRaisesRegex(ValueError, "exact authored scene|missing action-owned"):
                self.check(altered, log)


if __name__ == "__main__":
    unittest.main()
