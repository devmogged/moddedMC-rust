"""A guarded Invoker is source evidence, not an executable compost data map."""

import hashlib
import json
import tempfile
import unittest
import zipfile
from pathlib import Path
from types import SimpleNamespace

import port_factory_compost as compost


SUBJECT = ("demo/Items", "registerCompost", "()V")
CALLER = ("demo/Items", "init", "()V")
MEMBER = ("demo/ComposterAccess", "addEntry", compost.DESC)
ROOT = ("demo/Root", "ITEMS", f"L{compost.REGISTER};")
FIELD = ("demo/Items", "PLACER", f"L{compost.ARCH_HOLDER};")
PAIR = dict(item="demo:placer", item_field=FIELD, item_registry=ROOT)


def methods():
    return {
        SUBJECT: [("STATIC",), ("FLOAT", "0.65"), ("GETSTATIC", *FIELD),
                  compost.GET, compost.CAST, ("INVOKESTATIC", *MEMBER), ("RETURN",)],
        CALLER: [("STATIC",), ("GETSTATIC", *ROOT), ("INVOKEVIRTUAL", compost.REGISTER, "register", "()V"),
                 compost.FABRIC, ("IFEQ", "5"), ("INVOKESTATIC", *SUBJECT), ("RETURN",)],
    }


class GuardedCompost(unittest.TestCase):
    def test_exact_registered_operand_and_lifecycle(self):
        m = methods()
        row, = compost.source_calls(m, [PAIR])
        self.assertEqual(row, (SUBJECT, MEMBER, PAIR, 0.65))
        call, = compost.observed_guards(m, SUBJECT, ROOT)
        self.assertEqual(call, dict(caller=CALLER, test_at=2, call_at=4))
        for operand in (("FLOAT", "1.1"), ("FLOAT", "NaN"), ("INT", "1")):
            with self.subTest(operand=operand):
                m[SUBJECT][1] = operand
                self.assertEqual(list(compost.source_calls(m, [PAIR])), [])
        self.assertEqual(list(compost.source_calls(methods(), [dict(PAIR, item_field=(*FIELD[:1], "OTHER", FIELD[2]))])), [])

    def test_inverted_or_bypassed_branch_and_escaping_handle_fail_closed(self):
        for slot, op in ((1, ("GETSTATIC", "demo/Root", "BLOCKS", ROOT[2])),
                         (3, ("INVOKESTATIC", "demo/Platform", "isFabric", "()Z")),
                         (4, ("IFNE", "5")), (4, ("IFEQ", "4"))):
            m = methods()
            m[CALLER][slot] = op
            with self.subTest(op=op):
                self.assertEqual(compost.observed_guards(m, SUBJECT, ROOT), [])
        m = methods()
        m["demo/A", "callOther", "()V"] = [("STATIC",), ("INVOKESTATIC", *SUBJECT), ("RETURN",)]
        self.assertEqual(compost.observed_guards(m, SUBJECT, ROOT), [])
        m["demo/A", "callOther", "()V"] = [("STATIC",), ("LAMBDA", "run", "()Ljava/lang/Runnable;", "STATIC", *SUBJECT)]
        self.assertEqual(compost.observed_guards(m, SUBJECT, ROOT), [])

    def test_only_exact_invoker_and_common_declared_mixin(self):
        hook = dict(owner=MEMBER[0], method=MEMBER[1] + MEMBER[2], kind="mixin", operation="Invoker",
                    client_only=False, annotation={"@": compost.INVOKER, "value": "add"},
                    target_classes=[compost.COMPOSTER], targets=[compost.COMPOSTER + ".add"])
        self.assertTrue(compost.hook_matches(hook, MEMBER))
        for change in ({"client_only": True}, {"operation": "Inject"},
                       {"targets": ["demo/Composter.add"]}, {"annotation": {"@": compost.INVOKER, "value": "other"}}):
            with self.subTest(hook=change):
                self.assertFalse(compost.hook_matches(dict(hook, **change), MEMBER))
        self.assertFalse(compost.hook_matches(hook, (*MEMBER[:2], "()V")))
        with tempfile.TemporaryDirectory() as d:
            jar = Path(d) / "demo.jar"
            meta = b'[[mixins]]\nconfig = "demo.mixins.json"\n'
            for changes, expected in (({}, 1), ({"plugin": "demo.Switch"}, 0),
                                      ({"client": ["ComposterAccess"]}, 0), ({"mixins": "ComposterAccess"}, 0)):
                body = json.dumps(dict({"package": "demo", "mixins": ["ComposterAccess"]}, **changes)).encode()
                hashes = {}
                with zipfile.ZipFile(jar, "w") as z:
                    for kind, path, raw in (("other", "META-INF/neoforge.mods.toml", meta),
                                            ("mixin", "demo.mixins.json", body)):
                        z.writestr(path, raw)
                        hashes[kind, path] = hashlib.sha256(raw).hexdigest()
                with self.subTest(config=changes), zipfile.ZipFile(jar) as z:
                    release = SimpleNamespace(hashes=hashes)
                    self.assertEqual(len(compost.configured_common(z, release, "neoforge", MEMBER[0])), expected)
                    self.assertEqual(compost.configured_common(z, release, "fabric", MEMBER[0]), [])
