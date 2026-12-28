"""Keep actual native and served notice custody independent of extra credits."""

from io import BytesIO
import unittest
from warnings import catch_warnings, simplefilter
from zipfile import ZipFile

from port_asset_notice import verify


class AssetNoticeTests(unittest.TestCase):
    prefix = "assets/example/moddedmc/notices/license"
    license = b"Original notice\r\n"

    def check(self, entries, *, served=True):
        buf = BytesIO()
        with ZipFile(buf, "w") as archive, catch_warnings():
            simplefilter("ignore", UserWarning)
            for name, data in entries:
                archive.writestr(name, data)
        with ZipFile(buf) as archive:
            return verify(archive, "example", self.license, served=served)

    def test_native_exact_bytes_and_no_substitution(self):
        self.assertEqual(self.check([("LICENSE.md", self.license)], served=False), "LICENSE.md")
        with self.assertRaisesRegex(ValueError, "wrong source notice bytes"):
            self.check([("LICENSE.md", self.license.replace(b"\r\n", b"\n"))], served=False)
        with self.assertRaisesRegex(ValueError, "missing exact source notice"):
            self.check([(self.prefix + ".txt", self.license)], served=False)

    def test_served_uses_exact_namespace_and_collision_order(self):
        self.assertEqual(self.check([(self.prefix + ".txt", b"Other credits"),
                                     (self.prefix + "-1.txt", b"Second notice"),
                                     (self.prefix + "-2.txt", self.license)]),
                         self.prefix + "-2.txt")
        for entries in ([("LICENSE.md", self.license)],
                        [(self.prefix.replace("/example/", "/another/") + ".txt", self.license)],
                        [(self.prefix + ".txt", b"Other credits"), (self.prefix + "-2.txt", self.license)]):
            with self.subTest(entries=entries), self.assertRaisesRegex(ValueError, "missing exact source notice"):
                self.check(entries)

    def test_rejects_hidden_alias_in_selected_notice(self):
        for name, served in ((self.prefix + ".txt", True), ("LICENSE.md", False)):
            with self.subTest(name=name):
                buf = BytesIO()
                alias = name + "Xhidden"
                with ZipFile(buf, "w") as archive:
                    archive.writestr(alias, self.license)
                raw = buf.getvalue()
                self.assertEqual(raw.count(alias.encode()), 2)
                raw = raw.replace(alias.encode(), name.encode() + b"\x00hidden")
                with ZipFile(BytesIO(raw)) as archive:
                    self.assertEqual(archive.getinfo(name).filename, name)
                    with self.assertRaisesRegex(ValueError, "noncanonical notice path"):
                        verify(archive, "example", self.license, served=served)

    def test_rejects_ambiguous_notice(self):
        name = self.prefix + ".txt"
        with self.assertRaisesRegex(ValueError, "duplicate notice"):
            self.check([(name, b"a different notice"), (name, self.license)])


if __name__ == "__main__":
    unittest.main()
