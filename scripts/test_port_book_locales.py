"""All strings here are synthetic. No real mod or guide is included in the fixture."""
import base64
from contextlib import redirect_stderr, redirect_stdout
import io
import json
import hashlib
from pathlib import Path
import sys
import unittest
from unittest.mock import patch
import zipfile

import port_books
import test_port_books


class LocaleBooks(unittest.TestCase):
    def setUp(self):
        en = test_port_books.Books()
        en.setUp()
        self.addCleanup(en.doCleanups)
        en.policy.update(layout="entities", categories=[])
        en.pages["reef/fish"].pop("required_progression")
        en.pages["root"]["entity_buttons"] = [
            dict(page=0, hover_text="fish", linked_page="reef/fish.json")]
        en.text.update(root="English synthetic index.", **{"reef/fish": "An English fish."})
        self.book = en.jar()
        self.policy = en.policy

    def pin(self):
        with open(self.book, "rb") as file:
            sha = hashlib.file_digest(file, "sha256").hexdigest()
        lock = dict(format=1,mods=["demo"],modules={"book":{"path":port_books.OUTPUT}},sha256=sha)
        return lock, sha

    def append(self, entries):
        with zipfile.ZipFile(self.book, "a") as archive:
            for path, data in entries:
                archive.writestr("assets/demo/"+path, data)

    def test_only_declared_pages_and_real_locale_tokens_are_visible(self):
        self.append([("lang/es_es.json", json.dumps({"intro": "Índice", "fish": "Pez"})),
                     ("books/es_es/root.txt", "Primera línea<NEWLINE>Texto aquí."),
                     ("books/es_es/unknown.txt", "Not a registered page"),
                     ("books/not_a_locale/reef/fish.txt", "Outside allowed folder"),
                     ("books/de_de/reef/fish.txt", "Fisch."),
                     ("lang/fr_fr.json", json.dumps({"intro": "Sommaire"}))])
        en = port_books.select(self.book,self.policy)
        local = port_books.select(self.book,self.policy,localized_sha=self.pin()[1])
        self.assertEqual(port_books.module(en),port_books.module(local))
        staged = {k:base64.b64decode(v).decode() for k,v in port_books.resources(local).items()}
        folder = "data/demo/guide/locales/"
        expected = {folder+"es_es/root.0.bin":"Primera línea\nTexto aquí.",
                    folder+"es_es/root.title.bin":"Índice", folder+"es_es/reef/fish.title.bin":"Pez",
                    folder+"de_de/reef/fish.0.bin":"Fisch.", folder+"fr_fr/root.title.bin":"Sommaire"}
        self.assertEqual({k:v for k,v in staged.items() if k.startswith(folder)},expected)
        self.assertEqual(staged["data/demo/guide/reef/fish.0.bin"],"An English fish.")
        self.assertNotIn(folder+"es_es/reef/fish.0.bin",staged)

    def test_malformed_optional_label_file_does_not_discard_valid_localized_prose(self):
        self.append([
            ("lang/pl_pl.json", '{"intro":"Unparsed title" "fish":"Unparsed fish"}'),
            ("lang/sv_se.json", b'{"intro":"\xff"}'),
            ("books/pl_pl/reef/fish.txt", "Invented Polish-locale body."),
            ("books/sv_se/root.txt", "Invented Swedish-locale body."),
            ("lang/es_es.json", json.dumps({"intro": "Invented local index", "fish": "Invented local fish"})),
            ("books/es_es/reef/fish.txt", "Invented Spanish-locale body."),
            ("lang/fr_fr.json", '{"intro":"First","intro":"Conflicting","fish":"Local fish"}'),
        ])
        baseline = port_books.select(self.book, self.policy)
        lock, sha = self.pin()
        self.assertEqual(port_books.verified_locale_source(self.book, self.policy, lock), sha)
        localized = port_books.select(self.book, self.policy, localized_sha=sha)
        self.assertEqual(port_books.module(baseline), port_books.module(localized))
        self.assertEqual(localized["unavailable_locale_labels"], ["pl_pl", "sv_se"])
        self.assertEqual(localized["locales"]["pl_pl"], {"reef/fish.0.bin": "Invented Polish-locale body."})
        self.assertEqual(localized["locales"]["sv_se"], {"root.0.bin": "Invented Swedish-locale body."})
        self.assertEqual(localized["locales"]["es_es"], {
            "root.title.bin": "Invented local index", "reef/fish.title.bin": "Invented local fish",
            "reef/fish.0.bin": "Invented Spanish-locale body.",
        })
        self.assertEqual(localized["locales"]["fr_fr"], {"reef/fish.title.bin": "Local fish"})
        expected = port_books.resources(baseline)
        expected.update({
            "data/demo/guide/locales/" + locale + "/" + key: base64.b64encode(body.encode()).decode()
            for locale, rows in localized["locales"].items() for key, body in rows.items()
        })
        self.assertEqual(port_books.resources(localized), expected)

        # The packer's JSON continues to occupy stdout alone. Diagnostics
        # identify unavailable locales without printing their private text.
        port = Path(self.book).parent / "pack-port"
        (port / "src").mkdir(parents=True)
        (port / "book-rules.json").write_text(json.dumps(self.policy), encoding="utf-8")
        (port / "module-lock.json").write_text(json.dumps(lock), encoding="utf-8")
        (port / port_books.OUTPUT).write_bytes(port_books.module(baseline))
        stdout, stderr = io.StringIO(), io.StringIO()
        with patch.object(sys, "argv", ["port_books.py", self.book, "--port", str(port), "--pack"]), \
                redirect_stdout(stdout), redirect_stderr(stderr):
            self.assertEqual(port_books.main(), 0)
        self.assertEqual(json.loads(stdout.getvalue()), expected)
        self.assertEqual(stderr.getvalue().splitlines(), [
            "guide pl_pl: malformed optional labels; using English titles",
            "guide sv_se: malformed optional labels; using English titles",
        ])

    def test_malformed_required_english_labels_still_fail(self):
        with zipfile.ZipFile(self.book) as archive:
            entries = {name: archive.read(name) for name in archive.namelist()}
        entries["assets/demo/lang/en_us.json"] = b'{"intro":"Missing comma" "fish":"Fish"}'
        with zipfile.ZipFile(self.book, "w") as archive:
            for name, raw in entries.items():
                archive.writestr(name, raw)
        with self.assertRaisesRegex(ValueError, "assets/demo/lang/en_us.json"):
            port_books.select(self.book, self.policy, localized_sha=self.pin()[1])

    def test_malformed_localized_prose_still_fails(self):
        self.append([("books/es_es/root.txt", b"\xff")])
        with self.assertRaises(UnicodeDecodeError):
            port_books.select(self.book, self.policy, localized_sha=self.pin()[1])

    def test_localized_bytes_must_come_from_the_exact_locked_archive(self):
        lock, sha = self.pin()
        self.assertEqual(port_books.verified_locale_source(self.book, self.policy, lock), sha)
        self.append([("books/es_es/root.txt","New translation without a corresponding release pin.")])
        self.assertIsNone(port_books.verified_locale_source(self.book, self.policy, lock))
        with self.assertRaisesRegex(ValueError,"locale source changed"):
            port_books.select(self.book,self.policy,localized_sha=sha)
        newer, _ = self.pin()
        for malformed in ({**newer,"mods":["other"]}, {**newer,"mods":"demo"}, {**newer,"mods":None},
                          {**newer,"mods":[{}]}, {**newer,"modules":{}}, {**newer,"format":2}):
            self.assertIsNone(port_books.verified_locale_source(self.book,self.policy,malformed))

    def test_default_behavior_is_unchanged_and_locale_bounds_are_enforced(self):
        self.append([("books/es_es/root.txt","x"*65537)])
        self.assertNotIn("locales",port_books.select(self.book,self.policy))
        with self.assertRaisesRegex(ValueError,"exceeds staging limit"):
            port_books.select(self.book,self.policy,localized_sha=self.pin()[1])


if __name__ == "__main__":
    unittest.main()
