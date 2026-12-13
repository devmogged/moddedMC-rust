"""Build contributor line statistics from the complete public main history.

Run: python scripts/site-contributors.py --repo . --ref HEAD --out site/contributors.json
No GitHub statistics API, merge-diff double counting, or private/submodule histories.
"""
import argparse
import datetime as dt
import json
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
FIELDS = ("commits", "non_merge_commits", "additions", "deletions")


def identity(name, email):
    noreply = re.fullmatch(r"(?:\d+\+)?([^@]+)@users\.noreply\.github\.com", email, re.I)
    if noreply:
        login = noreply[1]
        return ALIASES.get(login.casefold(), login)
    return ALIASES.get(name.casefold(), name or "Unknown author")


def parse_log(lines):
    """Aggregate by UTC author day. Git omits merge diffs; binary numstat fields are '-'. """
    authors = {}
    current = None
    for line in lines:
        line = line.rstrip("\r\n")
        if line.startswith("\x1e"):
            sha, timestamp, name, email, parents = line[1:].split("\t", 4)
            if not re.fullmatch(r"[0-9a-f]{40,64}", sha):
                raise ValueError("Invalid commit header")
            day = dt.datetime.fromtimestamp(int(timestamp), dt.timezone.utc).date().isoformat()
            author = identity(name, email)
            current = authors.setdefault(author, {}).setdefault(day, dict.fromkeys(FIELDS, 0))
            current["commits"] += 1
            is_merge = len(parents.split()) > 1
            if not is_merge:
                current["non_merge_commits"] += 1
            else:
                current = None
        elif current is not None:
            parts = line.split("\t", 2)
            if len(parts) == 3 and parts[0].isdigit() and parts[1].isdigit():
                current["additions"] += int(parts[0])
                current["deletions"] += int(parts[1])
    return [
        {"author": author, "days": [{"day": day, **metrics} for day, metrics in sorted(days.items())]}
        for author, days in sorted(authors.items(), key=lambda pair: pair[0].casefold())
    ]


def collect(repo, ref):
    def git(*args):
        return subprocess.check_output(["git", "-C", str(repo), *args], text=True).strip()

    if git("rev-parse", "--is-shallow-repository") != "false":
        raise ValueError("Contributor statistics need complete Git history, not a shallow checkout")
    commit = git("rev-parse", "--verify", ref + "^{commit}")
    command = [
        "git", "-C", str(repo), "log", "--root", "--diff-merges=off", "--numstat",
        "--find-renames=50%", "--no-ext-diff", "--no-textconv", "--ignore-submodules=all",
        "--format=%x1e%H%x09%at%x09%an%x09%ae%x09%P", commit, "--",
    ]
    with subprocess.Popen(command, stdout=subprocess.PIPE, text=True, encoding="utf-8", errors="replace") as process:
        authors = parse_log(process.stdout)
        if process.wait():
            raise RuntimeError("git log failed")
    expected = int(git("rev-list", "--count", commit))
    actual = sum(day["commits"] for author in authors for day in author["days"])
    if actual != expected:
        raise ValueError(f"Incomplete history: expected {expected} commits, parsed {actual}")
    return {
        "schema": 1,
        "commit": commit,
        "generated": dt.datetime.now(dt.timezone.utc).isoformat(),
        "reachable_commits": expected,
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
