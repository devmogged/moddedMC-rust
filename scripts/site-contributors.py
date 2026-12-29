"""Build detailed contributor statistics from the complete public main history.

Run: python3 scripts/site-contributors.py --repo . --ref HEAD --out site/contributors.json
No GitHub statistics API, merge-diff double counting, or private/submodule histories.
"""
import argparse
import datetime as dt
import json
import os
from pathlib import Path
import re
import subprocess

# Public author-name aliases used in this project's Git history. Never publish email addresses.
ALIASES = {
    "noel alex": "Noel-Alex",
    "noel-alex": "Noel-Alex",
    "ali khan": "sting-raider",
    "sting-raider": "sting-raider",
    "kaustuv mohapatra": "KaustuvMohapatra",
    "kaustuvmohapatra": "KaustuvMohapatra",
    "abdul taufeeq": "trippusultan",
}
AREA_ORDER = ("mods", "core", "client", "tooling", "tests", "docs", "site", "other")
LANG_ORDER = ("rs", "py", "data", "java", "md", "web", "shell", "other")
SIZE_THRESHOLDS = (10, 100, 500, 2000)

CORE_TOP_DIRS = frozenset({"host", "api", "engine", "packer", "recompiler"})
CLIENT_TOP_DIRS = frozenset({"companion", "app", "client-testkit", "reference-client-testkit"})
TOOLING_TOP_DIRS = frozenset({"scripts", ".github", ".agents", "agent"})
TESTS_TOP_DIRS = frozenset({"tests", "packs"})
DOC_ROOT_FILES = frozenset({
    "README.md", "AGENTS.md", "CLAUDE.md", "GEMINI.md",
    "DESIGN.md", "PRODUCT.md", "CONTRIBUTING.md", "CODE_OF_CONDUCT.md",
})
DATA_EXTS = frozenset({".json", ".toml", ".yml", ".yaml"})
WEB_EXTS = frozenset({".js", ".mjs", ".cjs", ".ts", ".tsx", ".jsx", ".html", ".css", ".svg"})
SHELL_EXTS = frozenset({".ps1", ".psm1", ".sh", ".bash"})
RENAME_BRACE_RE = re.compile(r"\{[^{}]* => ([^{}]*)\}")


def identity(name, email):
    noreply = re.fullmatch(r"(?:\d+\+)?([^@]+)@users\.noreply\.github\.com", email, re.I)
    if noreply:
        login = noreply[1]
        return ALIASES.get(login.casefold(), login)
    return ALIASES.get(name.casefold(), name or "Unknown author")


def normalize_numstat_path(raw_path):
    """Resolve git --numstat rename syntax to the destination path."""
    path = raw_path.strip()
    if path.startswith('"') and path.endswith('"'):
        path = path[1:-1]
    if " => " in path:
        if "{" in path and "}" in path:
            path = RENAME_BRACE_RE.sub(r"\1", path)
        else:
            path = path.split(" => ", 1)[1]
    return re.sub(r"/{2,}", "/", path).lstrip("/")


def classify_lang(path):
    lower = path.lower()
    if lower.endswith(".rs") or lower.endswith(".rs.in"):
        return "rs"
    if lower.endswith(".py"):
        return "py"
    if lower.endswith(".java"):
        return "java"
    if lower.endswith(".md"):
        return "md"
    dot = lower.rfind(".")
    ext = lower[dot:] if dot > lower.rfind("/") else ""
    if ext in DATA_EXTS:
        return "data"
    if ext in WEB_EXTS:
        return "web"
    if ext in SHELL_EXTS:
        return "shell"
    return "other"


def classify_path(raw_path):
    """Return (area, mod_name_or_None, lang) for a numstat path."""
    path = normalize_numstat_path(raw_path)
    if not path:
        return "other", None, "other"
    lang = classify_lang(path)
    parts = path.split("/")
    top = parts[0]
    if top == "mods":
        mod = parts[1] if len(parts) > 2 and not parts[1].startswith(".") else None
        return "mods", mod, lang
    if top in CORE_TOP_DIRS:
        return "core", None, lang
    if top in CLIENT_TOP_DIRS:
        return "client", None, lang
    if top in TOOLING_TOP_DIRS:
        return "tooling", None, lang
    if top in TESTS_TOP_DIRS:
        return "tests", None, lang
    if top == "docs" or (len(parts) == 1 and top in DOC_ROOT_FILES):
        return "docs", None, lang
    if top == "site":
        return "site", None, lang
    return "other", None, lang


def size_bucket(lines_changed):
    for index, limit in enumerate(SIZE_THRESHOLDS):
        if lines_changed <= limit:
            return index
    return len(SIZE_THRESHOLDS)


def _new_day_bucket():
    return {
        "commits": 0,
        "non_merge_commits": 0,
        "additions": 0,
        "deletions": 0,
        "files": 0,
        "max_commit": 0,
        "sizes": [0, 0, 0, 0, 0],
        "hours": {},
        "areas": {},
        "langs": {},
        "mods": {},
    }


def _bump_triplet(mapping, key, adds, dels):
    entry = mapping.get(key)
    if entry is None:
        mapping[key] = [adds, dels, 1]
    else:
        entry[0] += adds
        entry[1] += dels
        entry[2] += 1


def _finalize_commit(day_bucket, commit_lines):
    if day_bucket is None or commit_lines is None:
        return
    if commit_lines > day_bucket["max_commit"]:
        day_bucket["max_commit"] = commit_lines
    day_bucket["sizes"][size_bucket(commit_lines)] += 1


def parse_log(lines):
    """Aggregate by UTC author day. Git omits merge diffs; binary numstat fields are '-'."""
    authors = {}
    current = None
    commit_lines = None

    for line in lines:
        line = line.rstrip("\r\n")
        if line.startswith("\x1e"):
            _finalize_commit(current, commit_lines)
            sha, timestamp, name, email, parents = line[1:].split("\t", 4)
            if not re.fullmatch(r"[0-9a-f]{40,64}", sha):
                raise ValueError("Invalid commit header")
            stamp = dt.datetime.fromtimestamp(int(timestamp), dt.timezone.utc)
            day = stamp.date().isoformat()
            hour_key = str(stamp.hour)
            author = identity(name, email)
            bucket = authors.setdefault(author, {}).setdefault(day, _new_day_bucket())
            bucket["commits"] += 1
            bucket["hours"][hour_key] = bucket["hours"].get(hour_key, 0) + 1
            is_merge = len(parents.split()) > 1
            if not is_merge:
                bucket["non_merge_commits"] += 1
                current = bucket
                commit_lines = 0
            else:
                current = None
                commit_lines = None
        elif current is not None and line:
            parts = line.split("\t", 2)
            if len(parts) != 3:
                continue
            adds_s, dels_s, raw_path = parts
            is_text = adds_s.isdigit() and dels_s.isdigit()
            is_binary = adds_s == "-" and dels_s == "-"
            if not (is_text or is_binary):
                continue
            adds = int(adds_s) if is_text else 0
            dels = int(dels_s) if is_text else 0
            current["additions"] += adds
            current["deletions"] += dels
            current["files"] += 1
            commit_lines += adds + dels

            area, mod_name, lang = classify_path(raw_path)
            _bump_triplet(current["areas"], area, adds, dels)
            _bump_triplet(current["langs"], lang, adds, dels)
            if mod_name:
                _bump_triplet(current["mods"], mod_name, adds, dels)

    _finalize_commit(current, commit_lines)

    result = []
    for author, days in sorted(authors.items(), key=lambda pair: pair[0].casefold()):
        serialized_days = []
        for day, metrics in sorted(days.items()):
            entry = {
                "day": day,
                "commits": metrics["commits"],
                "non_merge_commits": metrics["non_merge_commits"],
                "additions": metrics["additions"],
                "deletions": metrics["deletions"],
                "files": metrics["files"],
                "max_commit": metrics["max_commit"],
                "sizes": metrics["sizes"],
                "hours": {k: metrics["hours"][k] for k in sorted(metrics["hours"], key=int)},
            }
            if metrics["areas"]:
                entry["areas"] = {
                    area: metrics["areas"][area]
                    for area in AREA_ORDER
                    if area in metrics["areas"]
                }
            if metrics["langs"]:
                entry["langs"] = {
                    lang: metrics["langs"][lang]
                    for lang in LANG_ORDER
                    if lang in metrics["langs"]
                }
            if metrics["mods"]:
                entry["mods"] = {
                    mod: metrics["mods"][mod]
                    for mod in sorted(metrics["mods"])
                }
            serialized_days.append(entry)
        result.append({"author": author, "days": serialized_days})
    return result


def git_read_environment():
    """Keep a caller's Git redirection and config overrides out of public history reads."""
    env = {key: value for key, value in os.environ.items() if not key.upper().startswith("GIT_")}
    env.update(GIT_CONFIG_NOSYSTEM="1", GIT_CONFIG_GLOBAL=os.devnull, GIT_TERMINAL_PROMPT="0",
               GIT_NO_LAZY_FETCH="1", GIT_NO_REPLACE_OBJECTS="1")
    return env


def collect(repo, ref):
    repo = Path(repo).resolve(strict=True)
    env = git_read_environment()

    def git(*args):
        return subprocess.check_output(["git", "-C", str(repo), *args], text=True, env=env).strip()

    # Genuine subdirectories and linked worktrees are supported; an explicitly
    # selected bare repository may also supply its complete history.
    bare = git("rev-parse", "--is-bare-repository")
    if bare == "false":
        checkout = Path(git("rev-parse", "--show-toplevel")).resolve(strict=True)
        if checkout != repo and checkout not in repo.parents:
            raise ValueError("Contributor history checkout differs from the requested repository")
    elif bare == "true":
        if Path(git("rev-parse", "--absolute-git-dir")).resolve(strict=True) != repo:
            raise ValueError("Contributor history bare repository differs from the requested repository")
    else:
        raise ValueError("Cannot verify contributor history repository context")

    if git("rev-parse", "--is-shallow-repository") != "false":
        raise ValueError("Contributor statistics need complete Git history, not a shallow checkout")
    commit = git("rev-parse", "--verify", ref + "^{commit}")
    command = [
        "git", "-C", str(repo), "log", "--root", "--diff-merges=off", "--numstat",
        "--find-renames=50%", "--no-ext-diff", "--no-textconv", "--ignore-submodules=all",
        "--format=%x1e%H%x09%at%x09%an%x09%ae%x09%P", commit, "--",
    ]
    with subprocess.Popen(command, stdout=subprocess.PIPE, text=True, encoding="utf-8", errors="replace",
                          env=env) as process:
        authors = parse_log(process.stdout)
        if process.wait():
            raise RuntimeError("git log failed")
    expected = int(git("rev-list", "--count", commit))
    actual = sum(day["commits"] for author in authors for day in author["days"])
    if actual != expected:
        raise ValueError(f"Incomplete history: expected {expected} commits, parsed {actual}")
    all_days = [day["day"] for author in authors for day in author["days"]]
    return {
        "schema": 1,
        "commit": commit,
        "generated": dt.datetime.now(dt.timezone.utc).isoformat(),
        "reachable_commits": expected,
        "first_day": min(all_days) if all_days else None,
        "last_day": max(all_days) if all_days else None,
        "authors": authors,
    }


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--repo", type=Path, default=Path("."))
    parser.add_argument("--ref", default="HEAD")
    parser.add_argument("--out", type=Path, default=Path("site/contributors.json"))
    args = parser.parse_args()
    result = collect(args.repo, args.ref)
    args.out.parent.mkdir(parents=True, exist_ok=True)
    temp = args.out.with_suffix(".tmp")
    temp.write_text(json.dumps(result, ensure_ascii=False, separators=(",", ":")) + "\n", encoding="utf-8")
    temp.replace(args.out)
    print(f"Contributor history: {result['reachable_commits']} commits; {len(result['authors'])} authors")


if __name__ == "__main__":
    main()
