import importlib.util
import os
from pathlib import Path
import subprocess
import tempfile
import unittest
from unittest.mock import patch

spec = importlib.util.spec_from_file_location("site_contributors", Path(__file__).with_name("site-contributors.py"))
stats = importlib.util.module_from_spec(spec)
spec.loader.exec_module(stats)


def fixture_git_environment(base):
    env = stats.git_read_environment()
    template = base / "empty-template"
    template.mkdir()
    env["GIT_TEMPLATE_DIR"] = str(template)
    return env


class ContributorTests(unittest.TestCase):
    def test_aliases_merges_binary_and_breakdowns(self):
        header = lambda name, email, parents, ts=1767225600: (
            "\x1e" + "a" * 40 + f"\t{ts}\t" + name + "\t" + email + "\t" + parents + "\n"
        )
        authors = stats.parse_log([
            header("Noel Alex", "private@example.test", "", 1767225600),
            "12\t3\tmods/create/src/lib.rs\n",
            "-\t-\tsite/assets/image.png\n",
            header("Noel-Alex", "123+Noel-Alex@users.noreply.github.com", "b c", 1767229200),
            "900\t900\tignored-merge.rs\n",
            header("Ali Khan", "private2@example.test", "a", 1767232800),
            "2\t5\tscripts/build.py\n",
        ])
        result = {a["author"]: a["days"][0] for a in authors}
        self.assertEqual(
            result["Noel-Alex"],
            {
                "day": "2026-01-01",
                "commits": 2,
                "non_merge_commits": 1,
                "additions": 12,
                "deletions": 3,
                "files": 2,
                "max_commit": 15,
                "sizes": [0, 1, 0, 0, 0],
                "hours": {"0": 1, "1": 1},
                "areas": {"mods": [12, 3, 1], "site": [0, 0, 1]},
                "langs": {"rs": [12, 3, 1], "other": [0, 0, 1]},
                "mods": {"create": [12, 3, 1]},
            },
        )
        self.assertEqual(result["sting-raider"]["deletions"], 5)
        self.assertEqual(result["sting-raider"]["areas"], {"tooling": [2, 5, 1]})
        self.assertEqual(result["sting-raider"]["langs"], {"py": [2, 5, 1]})
        self.assertEqual(result["sting-raider"]["sizes"], [1, 0, 0, 0, 0])
        self.assertNotIn("example.test", str(authors))

    def test_rename_and_classification(self):
        self.assertEqual(
            stats.normalize_numstat_path("mods/quark/{old.rs => sub/new.rs}"),
            "mods/quark/sub/new.rs",
        )
        self.assertEqual(
            stats.normalize_numstat_path("docs/{sub => }/guide.md"),
            "docs/guide.md",
        )
        self.assertEqual(
            stats.normalize_numstat_path("old.txt => scripts/tool.ps1"),
            "scripts/tool.ps1",
        )
        self.assertEqual(stats.classify_path("mods/create/src/belt.rs.in"), ("mods", "create", "rs"))
        self.assertEqual(stats.classify_path("host/src/main.rs"), ("core", None, "rs"))
        self.assertEqual(stats.classify_path("companion/src/Main.java"), ("client", None, "java"))
        self.assertEqual(stats.classify_path("site/contributors.js"), ("site", None, "web"))
        self.assertEqual(stats.classify_path("README.md"), ("docs", None, "md"))
        self.assertEqual(stats.classify_path("Cargo.toml"), ("other", None, "data"))

    def test_size_buckets(self):
        self.assertEqual(stats.size_bucket(0), 0)
        self.assertEqual(stats.size_bucket(10), 0)
        self.assertEqual(stats.size_bucket(11), 1)
        self.assertEqual(stats.size_bucket(100), 1)
        self.assertEqual(stats.size_bucket(500), 2)
        self.assertEqual(stats.size_bucket(2000), 3)
        self.assertEqual(stats.size_bucket(2001), 4)

    def test_real_history(self):
        with tempfile.TemporaryDirectory() as folder:
            base = Path(folder)
            repo = base / "history"
            repo.mkdir()
            env = fixture_git_environment(base)

            def git(*args):
                subprocess.run(["git", "-C", str(repo), *args], check=True, stdout=subprocess.DEVNULL,
                               stderr=subprocess.DEVNULL, env=env)
            git("init", "-b", "main")
            git("config", "user.name", "Noel Alex")
            git("config", "user.email", "local@example.test")
            git("config", "core.autocrlf", "false")
            (repo / "mods" / "create" / "src").mkdir(parents=True)
            (repo / "mods" / "create" / "src" / "lib.rs").write_text("first\nsecond\n", encoding="utf-8")
            git("add", ".")
            git("commit", "-m", "initial")
            git("checkout", "-b", "other")
            (repo / "mods" / "create" / "src" / "lib.rs").write_text("first\nthird\n", encoding="utf-8")
            git("add", ".")
            git("commit", "-m", "edit")
            git("checkout", "main")
            git("merge", "--no-ff", "other", "-m", "merge")
            result = stats.collect(repo, "HEAD")
            self.assertEqual(result["reachable_commits"], 3)
            self.assertIsNotNone(result["first_day"])
            self.assertEqual(result["first_day"], result["last_day"])
            days = result["authors"][0]["days"]
            self.assertEqual(sum(d["commits"] for d in days), 3)
            self.assertEqual(sum(d["non_merge_commits"] for d in days), 2)
            self.assertEqual(sum(d["additions"] for d in days), 3)
            self.assertEqual(sum(d["deletions"] for d in days), 1)
            self.assertEqual(sum(d["files"] for d in days), 2)
            self.assertEqual(days[0]["mods"], {"create": [3, 1, 2]})

    def test_requested_history_ignores_ambient_git_redirect(self):
        with tempfile.TemporaryDirectory() as folder:
            base = Path(folder).resolve()
            public, caller = base / "public", base / "caller"
            linked, bare = base / "linked", base / "bare.git"
            env = fixture_git_environment(base)

            def git(repo, *args):
                return subprocess.check_output(["git", "-C", str(repo), *args], env=env,
                                               stderr=subprocess.DEVNULL)

            for repo, author, name in ((public, "Noel Alex", "visible.txt"),
                                       (caller, "Owned Caller Sentinel", "sentinel.txt")):
                repo.mkdir()
                git(repo, "init", "-b", "main")
                git(repo, "config", "user.name", author)
                git(repo, "config", "user.email", "fixture@example.test")
                git(repo, "config", "core.autocrlf", "false")
                (repo / "nested").mkdir()
                (repo / "nested" / name).write_bytes(b"owned fixture\n")
                git(repo, "add", ".")
                git(repo, "commit", "-m", "owned fixture")

            expected = git(public, "rev-parse", "HEAD").decode().strip()
            git(public, "worktree", "add", "--detach", str(linked), "HEAD")
            git(base, "clone", "--bare", "--no-hardlinks", str(public), str(bare))

            # An entirely owned replacement commit would otherwise change the
            # author of the requested object without changing its visible SHA.
            tree = git(public, "rev-parse", "HEAD^{tree}").decode().strip()
            replacement = git(public, "-c", "user.name=Owned Replacement",
                              "commit-tree", tree, "-m", "owned replacement").decode().strip()
            git(public, "replace", expected, replacement)
            replacement_env = dict(env)
            replacement_env.pop("GIT_NO_REPLACE_OBJECTS")
            self.assertEqual(subprocess.check_output(
                ["git", "-C", str(public), "show", "-s", "--format=%an", expected],
                env=replacement_env, text=True).strip(), "Owned Replacement")

            def caller_state():
                return (git(caller, "rev-parse", "HEAD"),
                        git(caller, "for-each-ref", "--format=%(refname) %(objectname)"),
                        git(caller, "--no-optional-locks", "status", "--porcelain=v1"),
                        (caller / ".git/config").read_bytes(), (caller / ".git/index").read_bytes(),
                        (caller / "nested/sentinel.txt").read_bytes())

            before = caller_state()
            try:
                with patch.dict(os.environ, {
                    "GIT_DIR": str(caller / ".git"), "GIT_WORK_TREE": str(caller),
                    "GIT_INDEX_FILE": str(caller / ".git/index"),
                    "GIT_OBJECT_DIRECTORY": str(caller / ".git/objects"),
                    "GIT_CONFIG_COUNT": "1", "GIT_CONFIG_KEY_0": "user.name",
                    "GIT_CONFIG_VALUE_0": "Inherited Caller",
                    "GIT_NO_LAZY_FETCH": "0", "GIT_NO_REPLACE_OBJECTS": "",
                }):
                    read_env = stats.git_read_environment()
                    self.assertEqual(read_env["GIT_NO_LAZY_FETCH"], "1")
                    self.assertEqual(read_env["GIT_NO_REPLACE_OBJECTS"], "1")
                    for requested in (public, public / "nested", linked, linked / "nested", bare):
                        with self.subTest(requested=requested):
                            result = stats.collect(requested, "HEAD")
                            self.assertEqual(result["commit"], expected)
                            self.assertEqual(result["reachable_commits"], 1)
                            self.assertEqual([row["author"] for row in result["authors"]], ["Noel-Alex"])
                            self.assertNotIn("sentinel", str(result))
                            self.assertEqual(result["authors"][0]["days"][0]["additions"], 1)

                # Even a checkout's own worktree redirection must not silently
                # make a different tree the requested contributor context.
                git(public, "config", "core.worktree", str(caller))
                try:
                    with self.assertRaisesRegex(ValueError, "checkout differs"):
                        stats.collect(public, "HEAD")
                finally:
                    git(public, "config", "--unset", "core.worktree")
            finally:
                self.assertEqual(caller_state(), before)


if __name__ == "__main__":
    unittest.main()
