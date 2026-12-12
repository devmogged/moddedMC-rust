"""Offline coverage for the public CI benchmark feed."""

import io
import json
import unittest
import zipfile

import site_perf


def sample_zip(name="perf-sample.json", **overrides):
    data = dict(schema=1, pairs=2, pr=27, sha="a" * 40, base_sha="b" * 40,
                metrics=[dict(key=key, base=20, head=19, label="untrusted") for key in site_perf.METRICS])
    buffer = io.BytesIO()
    with zipfile.ZipFile(buffer, "w", zipfile.ZIP_DEFLATED) as archive:
        archive.writestr(name, json.dumps({**data, **overrides}))
    return buffer.getvalue()


class SitePerf(unittest.TestCase):
    def test_rejects_bad_archives_and_incomplete_measurements(self):
        for sample in [sample_zip("../perf-sample.json"), sample_zip(sha="b" * 40),
                       sample_zip(extra=" " * 30000), sample_zip(metrics=[]),
                       sample_zip(metrics=[dict(key=k, base=2, head=float("inf")) for k in site_perf.METRICS])]:
            with self.assertRaises(ValueError):
                site_perf.sample_from_zip(sample)

    def test_publish_only_last_successful_run_for_the_merged_revision(self):
        repo = "owner/project"
        artifacts = [dict(id=i, workflow_run=dict(id=i), expired=False, size_in_bytes=500)
                     for i in range(1, 8)]
        def fetch(path):
            if "artifacts?" in path:
                return json.dumps(dict(artifacts=artifacts))
            if path.endswith("/zip"):
                return sample_zip()
            if "/pulls/" in path:
                return json.dumps(dict(merged_at="2026-12-11", head=dict(sha="c" * 40),
                                       base=dict(ref="main"), merge_commit_sha="d" * 40))
            index = int(path.split("/")[-1])
            return json.dumps(dict(event="pull_request" if index != 3 else "push",
                                   conclusion="success" if index != 4 else "failure",
                                   path=".github/workflows/perf-gate.yml" if index != 5 else "another.yml",
                                   updated_at=f"2026-12-0{index}T12:00:00Z",
                                   head_repository=dict(full_name=repo if index != 6 else "fork/project"),
                                   head_sha="c" * 40 if index != 7 else "e" * 40))
        runs = site_perf.collect(repo, fetch)
        self.assertEqual(len(runs), 1)
        self.assertEqual(runs[0]["url"], "https://github.com/owner/project/actions/runs/2")
        self.assertEqual(runs[0]["scenarios"][0]["metrics"][0],
                         dict(name="Tick mean", unit="ms", base=20, head=19))
        self.assertNotIn("untrusted", json.dumps(runs))

    def test_no_history_before_first_run(self):
        self.assertEqual(site_perf.collect("owner/project", lambda _: '{"artifacts":[]}'), [])


if __name__ == "__main__":
    unittest.main()
