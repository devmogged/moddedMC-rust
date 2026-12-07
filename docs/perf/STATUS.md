# Performance status

[Baseline procedure and evidence](BASELINE.md)

| Target | Starting point | Current | Vanilla 26.3 reference |
| --- | --- | --- | --- |
| Full BUJA working set of 200–400 MB, one explorer for ten minutes at view distance 10 | 28 of 33 staged archives loaded. The route timed out after reaching 1.60 GB peak. | 32 archives completed the route with 475 MB idle, 985 MB steady and 1.04 GB peak. Allocation diagnostics were enabled. | 623 MB idle, 1.41 GB steady, 1.42 GB peak over the full route |
| Wire traffic at 5–10% of starting traffic, by player and packet type | Packet instrumentation implemented | 5.08 MB/min in the completed 32-archive route. Chunk packets account for 85.7%. Companion capability matching is pending. | 4.67 MB per minute over the full route, with 94.5% from chunk and light packets |
| World footprint at most 10% of matched Anvil, with lossless import/export | 1.86 MB Pump, 23.7% of Anvil. Existing import/export lost the barrel block state on Java reload. | 2.44 MB lossless Pump import, 31.1% of Anvil. All 1,697 region records matched after export. Stock Java read the saved edits. | 7.85 MB, 1,685 terrain chunks with edits |
| Sustain 20 TPS and p99 below 50 ms at 100× vanilla's load | Fixture smoke tests in progress | 32-archive exploration averaged 20.00 TPS. The indexed cave run rose from 8.33 to 18.92 TPS with steady RSS down 23%. Capacity sweeps are pending. | Idle and four-chunk harness probes passed |
| Chunk generation at 5× vanilla throughput | Matched sweep pending | Baseline measurement in progress | Four-chunk generation probe passed |
| Render terrain out to a radius of 2,048 chunks | Pinned Pumpkin's chunk offset lookup stops at 32 chunks and Java client settings encode the distance in one signed byte | Newly requested. Verify with the official 26.3 client and shipped companion at the target radius while measuring server memory, traffic and TPS. | Stock Java chunk streaming is the near-distance reference |

Measurements so far use default gameplay behavior. Preset comparisons are pending.

The extended render distance is separate from simulation distance and from the view-distance-10 benchmarks. A radius of 2,048 chunks reaches 32,768 blocks from the player and covers about 13.2 million chunk positions in a circle. Measure a distance-dependent terrain representation before considering full-detail chunk streaming at that radius.

## Resume point

The latest 32-archive cave run passed at seed 20261126 and view distance 10. It measured 948 MB steady and 1.42 GB peak RSS. The official client resolved radrock, underweed and amber. Its next assertion, the north-facing chiseled limestone model, saw the shared jukebox carrier with no baked geometry. The first direct fallback probe timed out during the official client?s resource reload under concurrent machine load. The host suite passed 381 tests and the bot passed 14, including the carrier and overlay regressions. Clippy and the engine spawn-cap regression are pending.

Start by checking whether the chiseled limestone?s fallback item display renders at `(-1, 150, 3)`, including its north-facing orientation. Use the official client test, the same 32 archives and the local Create and Alex?s Caves release JARs. Compare the unmodified carrier assignment if needed. After the client case passes, run the scoped overlay and spawn-cap regressions and Clippy, then repeat the ten-minute path with `-Companion` and a production build. The capacity matrix is staged locally in `cache/perf/run-capacity-reference.ps1`. The 33rd archive, Waystones, still requires the private build?s `moddedmc:player_pair_slots` interface.

The working branches are `sol/perf-baseline` and `sol/logical-mob-spawn-caps`. The landing sequence still needs the engine branch verified and merged before the public pack pointer moves.
