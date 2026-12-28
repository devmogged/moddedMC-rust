"""Release JARs are data. Exercise the local text boundary and module update guards."""

import base64
import contextlib
import hashlib
import io
import json
import tempfile
import unittest
import zipfile
from pathlib import Path

import port_books
import port_modules


class Books(unittest.TestCase):
    def setUp(self):
        self.root = Path(self.enterContext(tempfile.TemporaryDirectory())).resolve()
        self.policy = dict(source="demo:books", id="demo:guide", layout="chapters",
                           categories=["general", "secrets"], unlisted=[])
        self.pages = {
            "root": dict(title="intro", text="root.txt", parent=""),
            "reef/fish": dict(title="fish", text="reef/fish.txt", parent="root.json",
                              required_progression="demo:blue_reef_secrets"),
        }
        self.text = {"root": "§lIndex§r\n • {Fish|reef/fish.json}", "reef/fish": "Local only ♥"}
        self.labels = {"intro": "Guide", "fish": "Fish"}

    def jar(self, name="book"):
        archive = self.root / f"{name}.jar"
        with zipfile.ZipFile(archive, "w") as jar:
            jar.writestr("fabric.mod.json", '{"id":"demo"}')
            jar.writestr("assets/demo/lang/en_us.json", json.dumps(self.labels))
            for key, page in self.pages.items():
                jar.writestr(f"assets/demo/books/{key}.json", json.dumps(page))
                jar.writestr(f"assets/demo/books/en_us/{key}.txt", self.text[key])
        return str(archive)

    def test_chapter_requires_review_on_unlock_change_and_keeps_prose_local(self):
        original = self.jar()
        selected = port_books.select(original, self.policy)
        generated = port_books.module(selected)
        self.assertIn(b'demo:blue_reef_secrets', generated)
        self.assertNotIn(b'Local only', generated)
        resources = port_books.resources(selected)
        self.assertEqual(base64.b64decode(resources["data/demo/guide/root.0.bin"]), b"Index")
        self.assertEqual(base64.b64decode(resources["data/demo/guide/reef/fish.0.bin"]).decode(), "Local only ♥")
        port = self.root / "port"
        (port / "src").mkdir(parents=True)
        (port / "Cargo.toml").write_text('[package]\nname="demo"\n')
        (port / "book-rules.json").write_text(json.dumps(self.policy))
        module = port / port_books.OUTPUT
        module.write_bytes(generated)
        entry = dict(port=str(port), jar=original)
        port_modules.refresh([entry], ["book"], explicit=True, write=True)
        receipt = port / "module-lock.json"
        locked = receipt.read_bytes()
        self.pages["reef/fish"]["required_progression"] = "demo:blue_reef_general"
        with self.assertRaisesRegex(ValueError, "changed access"):
            port_modules.refresh([dict(entry, jar=self.jar("new"), against=original)], explicit=True, write=True)
        self.assertEqual(module.read_bytes(), generated)
        self.assertEqual(receipt.read_bytes(), locked)

    def test_entity_buttons_preserve_order_and_require_review_of_unlisted_pages(self):
        self.policy.update(layout="entities", categories=[])
        self.pages["reef/fish"].pop("required_progression")
        self.pages["root"]["entity_buttons"] = []
        self.text["root"] = "two\nlines<NEWLINE>second paragraph"
        with self.assertRaisesRegex(ValueError, "unlisted"):
            port_books.select(self.jar(), self.policy)
        self.policy["unlisted"] = ["reef/fish"]
        book = port_books.select(self.jar(), self.policy)
        self.assertEqual(book["entries"]["root"]["links"], [])
        self.assertEqual(book["text"]["root"], "two lines\nsecond paragraph")
        self.policy["unlisted"] = []
        self.pages["root"]["entity_buttons"].append(dict(page=0, hover_text="fish", linked_page="reef/fish.json"))
        book = port_books.select(self.jar(), self.policy)
        self.assertEqual(book["entries"]["root"]["links"], ["reef/fish"])

    def test_unknown_invalid_translation_is_not_repaired(self):
        raw = b'{"one":"two" "three":"four"}'
        with self.assertRaises(ValueError):
            port_books.lang(raw, "assets/alexsmobs/lang/sv_se.json")

    def test_malformed_primary_guide_labels_still_reject_the_book(self):
        jar = Path(self.jar())
        with zipfile.ZipFile(jar.with_name("broken.jar"), "w") as broken, zipfile.ZipFile(jar) as source:
            for name in source.namelist():
                broken.writestr(name, "{" if name.endswith("en_us.json") else source.read(name))
        with self.assertRaisesRegex(ValueError, "en_us.json"):
            port_books.select(jar.with_name("broken.jar"), self.policy)

    def test_live_checks_gate_every_step_and_quote_dialog_text(self):
        self.text["root"] = "This is the start.\n{Fish|reef/fish.json}"
        self.text["reef/fish"] = "This is a rare fish."
        book = port_books.select(self.jar(), self.policy)
        args = (book, self.policy, "demo", "demo:guide")
        with self.assertRaisesRegex(ValueError, "research"):
            port_books.scenario(*args, None)
        with self.assertRaisesRegex(ValueError, "research"):
            port_books.scenario(*args, ["demo:codex", "Name\nstop"])
        script = port_books.scenario(*args, ["demo:codex", "Name"]).decode()
        self.assertIn('Name:"demo:blue_reef"}] 2', script)
        self.assertEqual(script.count("bot use-item off"), 2)
        self.assertIn("bot click demo:guide/entry/reef/fish", script)
        self.assertIn(r"contents .*This\ is\ a\ rare\ fish\.", script)

    def test_unknown_condition_or_broken_link_refuses_the_whole_guide(self):
        for bad in ["../other", "unknown", "root"]:
            self.text["root"] = "{Fish|" + bad + ".json}"
            with self.assertRaises(ValueError):
                port_books.select(self.jar(), self.policy)
        self.text["root"] = "Read {Fish|reef/fish.json} now"
        with self.assertRaisesRegex(ValueError, "embedded"):
            port_books.select(self.jar(), self.policy)
        self.text["root"] = "{Fish|reef/fish.json}"
        self.pages["reef/fish"]["required_progression"] = "demo:blue_reef_other"
        with self.assertRaisesRegex(ValueError, "unreviewed progression"):
            port_books.select(self.jar(), self.policy)
