"""Find the main revision immediately before the last ten merged PRs labelled perf."""

import json
import os
import subprocess

COUNT = 10
QUERY = """
query($owner: String!, $name: String!, $after: String) {
  repository(owner: $owner, name: $name) {
    pullRequests(first: 50, after: $after, states: MERGED, baseRefName: "main", labels: ["perf"],
                 orderBy: {field: UPDATED_AT, direction: DESC}) {
      nodes { number updatedAt mergedAt mergeCommit { oid } }
      pageInfo { hasNextPage endCursor }
    }
  }
}
"""


def pages(repo):
    owner, name = repo.split("/")
    args = ["gh", "api", "graphql", "-f", f"query={QUERY}", "-f", f"owner={owner}", "-f", f"name={name}"]
    cursor = []
    while True:
        data = json.loads(subprocess.check_output(args + cursor, timeout=45))
        pulls = data["data"]["repository"]["pullRequests"]
        yield pulls["nodes"]
        if not pulls["pageInfo"]["hasNextPage"]:
            return
        cursor = ["-f", "after=" + pulls["pageInfo"]["endCursor"]]


def reference(history, batches):
    # The first-parent chain fixes both the order and the upper bound, even on a rerun
    # of an older main. A PR can have new comments long after it merged.
    position = {sha: i for i, sha in enumerate(history)}
    merged = {}
    for batch in batches:
        for pull in batch:
            sha = (pull.get("mergeCommit") or {}).get("oid")
            if sha in position and pull.get("mergedAt"):
                merged[sha] = pull
        newest = sorted(merged, key=position.get)[:COUNT]
        # Every merge updates its PR. Once the remaining updates predate the
        # tenth merge there are no more recent merges on the next page.
        if len(newest) == COUNT and batch and batch[-1]["updatedAt"] < merged[newest[-1]]["mergedAt"]:
            break
    if len(merged) < COUNT:
        raise ValueError(f"Only {len(merged)} merged perf PRs on this main history, need {COUNT}")
    parent = position[newest[-1]] + 1
    if parent >= len(history):
        raise ValueError("Missing the first parent of the tenth merge")
    return dict(main=history[0], commit=history[parent],
                merges=[dict(pr=merged[sha]["number"], commit=sha) for sha in newest])


if __name__ == "__main__":
    chain = subprocess.check_output(["git", "rev-list", "--first-parent", "HEAD^"], text=True).splitlines()
    print(json.dumps(reference(chain, pages(os.environ["GITHUB_REPOSITORY"]))))
