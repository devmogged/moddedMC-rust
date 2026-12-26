"""Synthetic offline release-link audit controls. No release or asset requests."""

import contextlib
import copy
import io
import json
import re
from pathlib import Path
import tempfile
import unittest
from urllib.parse import quote

import check_release_asset_links as check

PREFIX = f"{check.WEB}/latest/download/"
TAG = "v0.2.0"
RELEASE_ID = 17


def release(*names):
    url = f"{check.API}/{RELEASE_ID}"
    return {
        "id": RELEASE_ID,
        "tag_name": TAG,
        "draft": False,
        "prerelease": False,
        "published_at": "2026-12-01T00:00:00Z",
        "url": url,
        "assets_url": f"{url}/assets",
        "html_url": f"{check.WEB}/tag/{TAG}",
        "assets": [
            {
                "id": i + 1,
                "name": name,
                "size": 10,
                "state": "uploaded",
                "browser_download_url": f"{check.WEB}/download/{TAG}/{quote(name, safe='')}",
            }
            for i, name in enumerate(names)
        ],
    }


class ReleaseAssetLinksTest(unittest.TestCase):
    def setUp(self):
        temp = tempfile.TemporaryDirectory()
        self.addCleanup(temp.cleanup)
        self.root = Path(temp.name)
        for relative, extensions in check.SCOPES:
            path = self.root / relative
            if extensions is None:
                path.parent.mkdir(parents=True, exist_ok=True)
                path.write_text("", encoding="utf-8")
            else:
                path.mkdir(parents=True, exist_ok=True)

    def put(self, relative, text):
        path = self.root / relative
        path.parent.mkdir(parents=True, exist_ok=True)
        path.write_text(text, encoding="utf-8")
        return path

    def test_markdown_source_updater_and_exact_asset_membership(self):
        self.put("README.md", f"[client]({PREFIX}moddedmc-companion.jar)\n")
        self.put("docs/setup/install.md", f"<{PREFIX}release%20notes.txt>\n"
                 "https://github.com/playit-cloud/playit-agent/releases/latest/download/playitd.exe\n")
        self.put("engine/moddedmc-host/src/companion.rs", f'const URL: &str = "{PREFIX}moddedmc-companion.jar";\n')
        self.put("agent/src/runtime.rs", f'const URL: &str = "{PREFIX}runtime.json";\n')
        self.put("app/src-tauri/tauri.conf.json", json.dumps({"endpoint": f"{PREFIX}latest.json"}))
        self.put("app/src-tauri/src/updater.rs", f'const URL: &str = "{PREFIX.replace(check.REPO, check.REPO.lower())}runtime.json";\n')
        self.put("docs/not-text.bin", f"{PREFIX}ignored.bin")
        tag, refs, explicit = check.audit(
            self.root,
            release("moddedmc-companion.jar", "release notes.txt", "runtime.json", "latest.json"),
            ["moddedmc-companion.jar"],
        )
        self.assertEqual(tag, TAG)
        self.assertEqual(set(refs), {"moddedmc-companion.jar", "release notes.txt", "runtime.json", "latest.json"})
        self.assertEqual(refs["moddedmc-companion.jar"], ["README.md:1", "engine/moddedmc-host/src/companion.rs:1"])
        self.assertEqual(explicit, {"moddedmc-companion.jar"})

    def test_missing_literal_and_explicit_distribution_requirement(self):
        self.put("README.md", f"[client]({PREFIX}moddedmc-companion.jar)\n")
        with self.assertRaisesRegex(ValueError, r"moddedmc-companion\.jar: README\.md:1"):
            check.audit(self.root, release("runtime.json", "latest.json"))
        self.put("README.md", "[Current installer](https://github.com/devmogged/moddedMC-rust/releases)\n")
        self.assertEqual(dict(check.audit(self.root, release("runtime.json"))[1]), {})
        with self.assertRaisesRegex(ValueError, r"moddedmc-companion\.jar: explicit requirement"):
            check.audit(self.root, release("runtime.json"), ["moddedmc-companion.jar"])

    def test_asset_lookup_is_case_sensitive(self):
        self.put("README.md", f"[runtime]({PREFIX}runtime.json)")
        with self.assertRaisesRegex(ValueError, "missing uploaded assets"):
            check.audit(self.root, release("Runtime.json"))

    def test_noncanonical_own_links_are_not_silently_ignored(self):
        invalid = [
            PREFIX,
            PREFIX + "../runtime.json",
            PREFIX + "%2Fruntime.json",
            PREFIX + "%252Fruntime.json",
            PREFIX + "%72untime.json",
            PREFIX + "runtime.json?extra=1",
            PREFIX + "runtime.json#anchor",
            PREFIX + "{asset}",
            PREFIX.replace("https:", "http:") + "runtime.json",
            PREFIX.replace("releases/latest/", "Releases/latest/") + "runtime.json",
        ]
        for url in invalid:
            with self.subTest(url=url):
                self.put("README.md", f"[runtime]({url})")
                with self.assertRaisesRegex(ValueError, "README.md:1"):
                    check.audit(self.root, release("runtime.json"))
        self.put("README.md", "")
        self.put("engine/moddedmc-host/src/bad.rs", f'const URL: &str = "{PREFIX}runtime.json)other";')
        with self.assertRaisesRegex(ValueError, "bad.rs:1"):
            check.audit(self.root, release("runtime.json"))

    def test_complete_url_only_values_do_not_truncate_to_existing_asset(self):
        malformed = [
            ("docs/install.html", f'<a href="{PREFIX}runtime.json)missing.jar">asset</a>'),
            ("docs/install.md", f'<a href="{PREFIX}runtime.json)missing.jar">asset</a>'),
            ("docs/install.html", f'<a href={PREFIX}runtime.json)missing.jar>asset</a>'),
            ("docs/install.md", f"<{PREFIX}runtime.json)missing.jar>"),
            ("docs/install.md", f"[broken]({PREFIX}runtime.json missing.jar)"),
            ("docs/install.md", f"{chr(96)}{PREFIX}runtime.json missing.jar{chr(96)}"),
            ("engine/moddedmc-host/src/bad.rs", f'const URL: &str = "{PREFIX}runtime.json missing.jar";'),
            ("app/src-tauri/tauri.conf.json", json.dumps({"endpoint": f"{PREFIX}runtime.json missing.jar"})),
            ("engine/moddedmc-host/src/bad.rs", f'const URL: &str = "{PREFIX}runtime.json'),
        ]
        for path, text in malformed:
            with self.subTest(path=path, text=text):
                self.put(path, text)
                with self.assertRaisesRegex(ValueError, re.escape(path) + ":1"):
                    check.audit(self.root, release("runtime.json"))
                self.put(path, "")

    def test_valid_delimited_values_and_prose_tokens(self):
        self.put("README.md", f'[Runtime]({PREFIX}runtime.json "description") and ({PREFIX}runtime.json).\n')
        self.put("docs/install.html", f'<a href="{PREFIX}runtime.json">asset</a>')
        self.put("docs/install.md", f"<{PREFIX}runtime.json> and {chr(96)}{PREFIX}runtime.json{chr(96)}")
        self.put("engine/moddedmc-host/src/companion.rs", f'const MESSAGE: &str = "Use {PREFIX}runtime.json for this server.";')
        self.put("app/src-tauri/tauri.conf.json", json.dumps({"endpoint": f"{PREFIX}runtime.json"}))
        _, refs, _ = check.audit(self.root, release("runtime.json"))
        self.assertEqual(len(refs["runtime.json"]), 7)

    def test_identity_stable_publication_and_asset_integrity_shape(self):
        mutations = [
            ("id", True), ("tag_name", "v0.2.0-beta"), ("draft", True),
            ("prerelease", True), ("published_at", None),
            ("url", "https://api.github.com/repos/other/repo/releases/17"),
            ("assets_url", f"{check.API}/18/assets"),
            ("html_url", f"{check.WEB}/tag/v0.3.0"),
            ("assets", None),
        ]
        for key, value in mutations:
            with self.subTest(key=key):
                invalid = release("runtime.json")
                invalid[key] = value
                with self.assertRaises(ValueError):
                    check.audit(self.root, invalid)
        good = release("runtime.json", "latest.json")
        for change in [
            {"id": 0}, {"id": True}, {"id": good["assets"][1]["id"]},
            {"name": "latest.json"}, {"name": "../runtime.json"},
            {"size": 0}, {"size": True}, {"state": "starter"},
            {"browser_download_url": f"{check.WEB}/download/v0.1.0/runtime.json"},
        ]:
            with self.subTest(change=change):
                invalid = copy.deepcopy(good)
                invalid["assets"][0].update(change)
                with self.assertRaises(ValueError):
                    check.audit(self.root, invalid)

    def test_partial_source_scope_and_source_symlink_refuse(self):
        (self.root / "agent/src").rmdir()
        with self.assertRaisesRegex(ValueError, "missing source scope"):
            check.audit(self.root, release("runtime.json"))
        (self.root / "agent/src").mkdir()
        target = self.put("outside.txt", f"{PREFIX}runtime.json")
        link = self.root / "docs/linked.md"
        try:
            link.symlink_to(target)
        except OSError:
            self.skipTest("symlink creation is unavailable")
        with self.assertRaisesRegex(ValueError, "expected plain file"):
            check.audit(self.root, release("runtime.json"))

    def test_cli_pass_fail_duplicate_metadata_and_bound(self):
        manifest = self.put("latest-release.json", json.dumps(release("runtime.json")))
        self.put("README.md", f"[runtime]({PREFIX}runtime.json)")
        args = ["--root", str(self.root), "--latest-release", str(manifest)]
        output = io.StringIO()
        errors = io.StringIO()
        with contextlib.redirect_stdout(output), contextlib.redirect_stderr(errors):
            self.assertEqual(check.main(args), 0)
            self.assertEqual(check.main([*args, "--require-asset", "moddedmc-companion.jar"]), 1)
            manifest.write_text('{"id":17,"id":18}', encoding="utf-8")
            self.assertEqual(check.main(args), 1)
        self.assertIn("1 distinct referenced assets", output.getvalue())
        self.assertIn("moddedmc-companion.jar", errors.getvalue())
        self.assertIn("duplicate release metadata key", errors.getvalue())
        with self.assertRaisesRegex(ValueError, "size bound"):
            check.read_bounded(manifest, limit=3)


if __name__ == "__main__":
    unittest.main()
