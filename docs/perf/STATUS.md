# Performance status

[Baseline procedure and evidence](BASELINE.md)

| Target | Starting point | Current | Vanilla 26.3 reference |
| --- | --- | --- | --- |
| Full BUJA working set of 200–400 MB, one explorer for ten minutes at view distance 10 | Partial pack reached 1.60 GB peak by 355 seconds, with 28 of 33 staged archives loaded | Full-pack registration and completed route pending | Exploratory route passed its 15-second smoke case |
| Wire traffic at 5–10% of starting traffic, by player and packet type | Packet instrumentation implemented, run pending | Baseline measurement in progress | Exploratory route pending |
| World footprint at most 10% of matched Anvil, with lossless import/export | 1.86 MB Pump, 23.7% of Anvil. Existing import/export lost the barrel block state on Java reload. | 2.44 MB lossless Pump import, 31.1% of Anvil. All 1,697 region records matched after export. Stock Java read the saved edits. | 7.85 MB, 1,685 terrain chunks with edits |
| Sustain 20 TPS and p99 below 50 ms at 100× vanilla's load | Fixture smoke tests in progress | Baseline measurement in progress | Idle and four-chunk harness probes passed |
| Chunk generation at 5× vanilla throughput | Matched sweep pending | Baseline measurement in progress | Four-chunk generation probe passed |

The `vanilla` preset is the default for comparisons. Report any `performance` preset separately and list the gameplay changes active in the run.
