"""Run with python scripts/test_port_progress.py. No network or game files needed."""
import importlib
import io
import json
import unittest
import zipfile
from contextlib import redirect_stderr, redirect_stdout
from unittest.mock import patch

progress = importlib.import_module("port-progress")


def release(identifier, number, day, channel="release", status="listed"):
    return {"id": identifier, "version_number": number, "version_type": channel, "status": status,
            "date_published": f"2026-01-{day:02}T00:00:00Z", "game_versions": ["1.20.1"],
            "loaders": ["forge"], "files": [{"primary": False, "filename": "sources.jar"},
                                           {"primary": True, "filename": "mod.jar", "hashes": {"sha512": "abc"}}]}


class ReleaseChecks(unittest.TestCase):
    def test_epic_knights_counts_registered_items_instead_of_leftover_ingot_labels(self):
        archive = io.BytesIO()
        with zipfile.ZipFile(archive, "w") as jar:
            names = ("steel_ingot", "bronze_ingot", "silver_ingot", "tin_ingot")
            jar.writestr("assets/magistuarmory/lang/en_us.json",
                         json.dumps({f"item.magistuarmory.{name}": name for name in names}))
        self.assertEqual(progress.original(archive, "magistuarmory"),
                         {("item", "steel_ingot"), ("item", "cat_ears_decoration")})

    def test_newest_listed_stable_by_date_across_minecraft_versions(self):
        old = release("old", "26.3-5", 1)
        old.update(game_versions=["26.3"], loaders=["fabric"])
        versions = [release("preview", "6", 5, "beta"), old, release("hidden", "7", 4, status="unlisted"),
                    release("latest", "1.20.1-2", 3), release("older", "3", 2)]
        row = progress.release_status("example", "26.3-5", versions)
        self.assertEqual((row["status"], row["id"], row["minecraft"]), ("different", "latest", ["1.20.1"]))
        self.assertEqual((row["filename"], row["sha512"]), ("mod.jar", "abc"))

    def test_only_a_unique_pin_can_be_current(self):
        versions = [release("a", "1", 1), release("b", "1", 2)]
        for pin, expected in [("b", "current"), ("a", "different"), ("1", "ambiguous-pin"),
                              ("removed", "missing-pin"), (None, "unpinned")]:
            with self.subTest(pin=pin):
                self.assertEqual(progress.release_status("example", pin, versions)["status"], expected)
        newer = versions + [release("c", "2", 3)]
        self.assertEqual(progress.release_status("example", "1", newer)["status"], "different")
        preview = release("preview", "2", 3, "alpha")
        self.assertEqual(progress.release_status("example", "2", [preview])["status"], "no-stable-release")

    def test_repeated_number_shows_each_loader_and_exact_build(self):
        fabric = release("fabric-id", "1", 1)
        fabric.update(loaders=["fabric"], game_versions=["1.21"])
        row = progress.release_status("example", "1", [fabric, release("forge-id", "1", 2)])
        self.assertEqual(row["matches"], [
            {"id": "fabric-id", "loaders": ["fabric"], "minecraft": ["1.21"]},
            {"id": "forge-id", "loaders": ["forge"], "minecraft": ["1.20.1"]},
        ])

    def test_shared_crate_reports_partial_failure_without_downloading_jars(self):
        ports = [("A", "first", "1", "a", "shared"), ("B", "second", "2", "b", "shared"),
                 ("C", None, None, "c", "manual"), ("D", "other", "3", "d", "other")]
        output = io.StringIO()
        with patch.object(progress, "PORTS", ports), redirect_stdout(output), patch.object(
            progress, "get", side_effect=[OSError("offline"), json.dumps([release("ok", "2", 1)])]
        ) as get:
            self.assertEqual(progress.check_releases(["shared", "manual", "--json"]), 1)
        self.assertEqual([row["status"] for row in json.loads(output.getvalue())], ["error", "current", "manual"])
        self.assertEqual([call.args[0] for call in get.call_args_list],
                         [f"https://api.modrinth.com/v2/project/{slug}/version" for slug in ("first", "second")])

    def test_unknown_selection_fails_before_lookup(self):
        with patch.object(progress, "get") as get, redirect_stderr(io.StringIO()), self.assertRaises(SystemExit):
            progress.check_releases(["unknown-crate"])
        get.assert_not_called()


if __name__ == "__main__":
    unittest.main()
