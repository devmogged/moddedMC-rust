"""Offline coverage for the public CI benchmark feed."""

import io
import json
import unittest
import zipfile

import site_perf
import perf_reference
import site_perf_history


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


class PerformanceComparison(unittest.TestCase):
    @staticmethod
    def fixture():
        return dict(schema=2, date="2026-12-15T13:12:31Z", commit="a" * 40,
                    runner=dict(cpu="Example", logical_processors=4),
                    mod_sets=dict(none=0, create=1, full=33), previous_mod_count=32,
                    settings=dict(seed=42, view_distance=10, simulation_distance=10),
                    reference=dict(main="a" * 40, commit="b" * 40,
                                   merges=[dict(pr=i, commit=f"{i:040x}") for i in range(1, 11)]),
                    java_version="26.3", artifacts=dict.fromkeys(["java", "main", "previous", "bot"], "a" * 64),
                    results=[dict(subject=role, set="none", scenario="perf-boot", ok=True,
                                  metrics=dict(boot_fresh_s=seconds, warn_lines=0, join_s=None))
                             for role, seconds in zip(("java", "main", "previous"), (10, 0.02, 0.03))])

    def test_reference_counts_merged_labelled_prs_on_this_first_parent_chain(self):
        chain = [f"{i:040x}" for i in range(30)]

        def pull(i):
            return dict(number=i, updatedAt="2026-12-15", mergedAt=f"2026-12-{30-i:02}",
                        mergeCommit=dict(oid=chain[i]))

        batches = [[pull(25), dict(pull(1), mergeCommit=dict(oid="f" * 40)), pull(2), pull(2)],
                   [pull(i) for i in range(20, 2, -2)]]
        result = perf_reference.reference(chain, batches)
        self.assertEqual([m["pr"] for m in result["merges"]], list(range(2, 21, 2)))
        self.assertEqual(result["commit"], chain[21])
        with self.assertRaisesRegex(ValueError, "need 10"):
            perf_reference.reference(chain, batches[:1])

    def test_preserve_subjects_zero_missing_metrics_and_rejected_pack(self):
        raw = self.fixture()
        raw["results"].append(dict(subject="main", set="full", scenario="perf-boot", ok=False,
                                   error="32 of 33 loaded. See /tmp/private", metrics=dict(boot_restart_s=0)))
        run = site_perf_history.record(raw)
        self.assertEqual(run["reference"]["commit"], "b" * 40)
        self.assertEqual([r["subject"] for r in run["results"]], ["java", "main", "previous", "main"])
        self.assertEqual(run["results"][1]["metrics"], dict(boot_fresh_s=0.02, warn_lines=0))
        self.assertEqual(run["results"][-1]["error"], "32 of 33 loaded.")
        self.assertNotIn("metrics", run["results"][-1])

    def test_legacy_record_never_becomes_a_reference(self):
        raw = self.fixture()
        raw.update(schema=1, results=raw["results"][1:2])
        del raw["results"][0]["subject"]
        run = site_perf_history.record(raw)
        self.assertNotIn("reference", run)
        self.assertEqual(run["results"][0]["subject"], "main")

    def test_startup_medians_include_the_first_launch_and_keep_every_pair(self):
        raw = self.fixture()
        sample = raw["results"][1]
        sample["metrics"].update(boot_fresh_s=0.77, boot_restart_s=0.04, peak_rss_mb=40)
        sample["repeats"] = [dict(boot_fresh_s=0.06, boot_restart_s=0.03),
                             dict(boot_fresh_s=0.08, boot_restart_s=0.05)]
        row = site_perf_history.record(raw)["results"][1]
        self.assertEqual(row["metrics"], dict(boot_fresh_s=0.08, boot_restart_s=0.04))
        self.assertEqual([p["boot_fresh_s"] for p in row["boot_pairs"]], [0.77, 0.06, 0.08])
        sample["scenario"] = "perf-idle"
        with self.assertRaises(ValueError):
            site_perf_history.record(raw)

    def test_archive_hashes_belong_to_each_pack_and_times_keep_submillisecond_resolution(self):
        raw = self.fixture()
        raw["archives"] = {role: {f"mod{i}": f"{i:064x}" for i in range(n)}
                           for role, n in (("main", 33), ("previous", 32))}
        raw["results"][1]["metrics"].update(boot_restart_s=0.022733709, cpu_seconds=0.25)
        run = site_perf_history.record(raw)
        self.assertEqual(len(run["archives"]["previous"]), 32)
        self.assertEqual(run["results"][1]["metrics"]["boot_restart_s"], 0.022734)
        self.assertEqual(run["results"][1]["metrics"]["cpu_seconds"], 0.25)
        del raw["archives"]["main"]["mod2"]
        with self.assertRaises(ValueError):
            site_perf_history.record(raw)

    def test_reject_ambiguous_or_unrelated_data(self):
        for corrupt in [lambda r: r["reference"].update(main="c" * 40),
                        lambda r: r["reference"]["merges"].pop(),
                        lambda r: r["reference"]["merges"][0].update(pr=2),
                        lambda r: r["results"][0].update(set="full"),
                        lambda r: r["results"].append(r["results"][0]),
                        lambda r: r["results"][0]["metrics"].update(tps=float("nan"))]:
            raw = self.fixture()
            corrupt(raw)
            with self.assertRaises(ValueError):
                site_perf_history.record(raw)


if __name__ == "__main__":
    unittest.main()
