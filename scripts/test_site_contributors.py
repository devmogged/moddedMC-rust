import importlib.util
from pathlib import Path
import subprocess
import tempfile
import unittest

spec = importlib.util.spec_from_file_location("site_contributors", Path(__file__).with_name("site-contributors.py"))
stats = importlib.util.module_from_spec(spec)
spec.loader.exec_module(stats)


class ContributorTests(unittest.TestCase):
    def test_aliases_merges_and_binary(self):
        header = lambda name, email, parents: "\x1e" + "a" * 40 + "\t1767225600\t" + name + "\t" + email + "\t" + parents + "\n"
        authors = stats.parse_log([
            header("Noel Alex", "private@example.test", ""), "12\t3\tcode.rs\n",
            "-\t-\timage.png\n",
            header("Noel-Alex", "123+Noel-Alex@users.noreply.github.com", "b c"),
            "900\t900\tignored-merge.rs\n",
            header("Ali Khan", "private2@example.test", "a"), "2\t5\tfile\n",
        ])
        result = {a["author"]: a["days"][0] for a in authors}
        self.assertEqual(result["Noel-Alex"], {"day": "2026-01-01", "commits": 2, "non_merge_commits": 1, "additions": 12, "deletions": 3})
        self.assertEqual(result["sting-raider"]["deletions"], 5)
        self.assertNotIn("example.test", str(authors))

    def test_real_history(self):
        with tempfile.TemporaryDirectory() as folder:
            repo = Path(folder)
            def git(*args):
                subprocess.run(["git", "-C", folder, *args], check=True, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
            git("init", "-b", "main")
            git("config", "user.name", "Noel Alex")
            git("config", "user.email", "local@example.test")
            git("config", "core.autocrlf", "false")
            (repo / "one.txt").write_text("first\nsecond\n", encoding="utf-8")
            git("add", ".")
            git("commit", "-m", "initial")
            git("checkout", "-b", "other")
            (repo / "one.txt").write_text("first\nthird\n", encoding="utf-8")
            git("add", ".")
            git("commit", "-m", "edit")
            git("checkout", "main")
            git("merge", "--no-ff", "other", "-m", "merge")
            result = stats.collect(repo, "HEAD")
            self.assertEqual(result["reachable_commits"], 3)
            days = result["authors"][0]["days"]
            self.assertEqual(sum(d["commits"] for d in days), 3)
            self.assertEqual(sum(d["non_merge_commits"] for d in days), 2)
            self.assertEqual(sum(d["additions"] for d in days), 3)
            self.assertEqual(sum(d["deletions"] for d in days), 1)


if __name__ == "__main__":
    unittest.main()
