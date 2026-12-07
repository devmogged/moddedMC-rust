# Performance status

[Baseline procedure and evidence](BASELINE.md)

| Target | Starting point | Current | Vanilla 26.3 reference |
| --- | --- | --- | --- |
| Full BUJA working set of 200–400 MB, one explorer for ten minutes at view distance 10 | 28 of 33 staged archives loaded. The route timed out after reaching 1.60 GB peak. | 32 archives loaded. Idle 785 MB, peak 1.80 GB. The route and replay timed out. | 623 MB idle, 1.41 GB steady, 1.42 GB peak over the full route |
| Wire traffic at 5–10% of starting traffic, by player and packet type | Packet instrumentation implemented | Timed-out routes yield no complete sample | 4.67 MB per minute over the full route, with 94.5% from chunk and light packets |
| World footprint at most 10% of matched Anvil, with lossless import/export | 1.86 MB Pump, 23.7% of Anvil. Existing import/export lost the barrel block state on Java reload. | 2.44 MB lossless Pump import, 31.1% of Anvil. All 1,697 region records matched after export. Stock Java read the saved edits. | 7.85 MB, 1,685 terrain chunks with edits |
| Sustain 20 TPS and p99 below 50 ms at 100× vanilla's load | Fixture smoke tests in progress | Baseline measurement in progress | Idle and four-chunk harness probes passed |
| Chunk generation at 5× vanilla throughput | Matched sweep pending | Baseline measurement in progress | Four-chunk generation probe passed |
| Render terrain out to a radius of 2,048 chunks | Pinned Pumpkin's chunk offset lookup stops at 32 chunks and Java client settings encode the distance in one signed byte | Newly requested. Verify with the official 26.3 client and shipped companion at the target radius while measuring server memory, traffic and TPS. | Stock Java chunk streaming is the near-distance reference |

The `vanilla` preset is the default for comparisons. Report any `performance` preset separately and list the gameplay changes active in the run.

The extended render distance is separate from simulation distance and from the view-distance-10 benchmarks. A radius of 2,048 chunks covers about 13.2 million chunk positions in a circle. Measure a distance-dependent terrain representation before considering full-detail chunk streaming at that radius.
