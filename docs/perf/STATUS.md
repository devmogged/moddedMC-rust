# Performance status

[Baseline procedure and evidence](BASELINE.md)

| Target | Starting point | Current | Vanilla 26.3 reference |
| --- | --- | --- | --- |
| Server process to ready within 20 ms without mods and 30 ms with BUJA | 173.54 s for a fresh run with 32 BUJA archives and allocation diagnostics | Five empty-mod boot pairs had medians of 97.43 / 94.69 ms fresh / restart. The latest 32-archive pair took 23.73 / 10.19 s fresh / restart. Prior pairs were 132.93 / 87.34 s and 22.99 / 18.87 s. First loopback login passed in 0.426 s once ready. | Java five-pair medians 10.05 / 8.22 s. Upstream Pumpkin medians 57.89 / 104.68 ms. |
| Full BUJA working set of 200â€“400 MB, one explorer for ten minutes at view distance 10 | 28 of 33 staged archives loaded. The route timed out after reaching 1.60 GB peak. | 32 archives with companion flags 127 and production allocation settings completed the route with 446 MB idle, 850 MB steady and 906 MB peak. | 732 MB idle, 1.69 GB steady, 1.70 GB peak over the full route |
| Wire traffic at 5â€“10% of starting traffic, by player and packet type | The starting archive set failed to complete exploration. The first completed asset-only run recorded 5.08 MB/min. | Post-join traffic with flags 255 was 0.84 MB/min stationary, 5.93 MB/min exploring and 3.81 MB/min in the active Create factory. The explorer received 6.28 MB/min with flags 127. | 4.44 MB/min over the full route, with 94.7% from chunk and light packets |
| World footprint at most 10% of matched Anvil, with lossless import/export | 1.86 MB Pump, 23.7% of Anvil. Existing import/export lost the barrel block state on Java reload. | 2.44 MB lossless Pump import, 31.1% of Anvil. All 1,697 region records matched after export. Stock Java read the saved edits. | 7.85 MB, 1,685 terrain chunks with edits |
| Sustain 20 TPS and p99 below 50 ms at 100Ã— vanilla's load | Fixture smoke tests in progress | Production exploration with flags 127 averaged 20.00 TPS. 21 of 119 p99 windows reached 50 ms. One factory sustained 19.99 TPS. The ten-factory setup failed 126 checks and the incomplete build ran at 9.35 TPS. A passing capacity boundary is pending. | Exploration averaged 20.00 TPS. 10 of 119 p99 windows reached 50 ms. Idle and four-chunk probes passed. |
| Chunk generation at 5Ã— vanilla throughput | Matched sweep pending | Baseline measurement in progress | Four-chunk generation probe passed |
| Render terrain out to a radius of 2,048 chunks | Pinned Pumpkin's chunk offset lookup stops at 32 chunks and Java client settings encode the distance in one signed byte | Newly requested. Verify with the official 26.3 client and shipped companion at the target radius while measuring server memory, traffic and TPS. | Stock Java chunk streaming is the near-distance reference |

Measurements so far use default gameplay behavior. Preset comparisons are pending.

The network target applies during play after the initial connection and resource-pack download. Compare settled play, exploration and active factory traffic in bytes per player per minute. Track one-second p95 and peak rates alongside those averages.

The extended render distance is separate from simulation distance and from the view-distance-10 benchmarks. A radius of 2,048 chunks reaches 32,768 blocks from the player and covers about 13.2 million chunk positions in a circle. Measure a distance-dependent terrain representation before considering full-detail chunk streaming at that radius.

## Resume point

The latest 32-archive cave run passed at seed 20261126 and view distance 10. It measured 948 MB steady and 1.42 GB peak RSS. The official client resolved radrock, underweed and amber. The official client matched the north-facing chiseled limestone display and observed its removal and re-creation after replacing the block. The pack-wide diagnostics step still reports missing model references. The host suite at the streamed-extraction and shape-cache checkpoint passed 391 tests with 22 ignored. The bot previously passed 14. Clippy and the engine spawn-cap regression are pending.

Measure the next registry build against `eb835bd161` with the same 32 archives. Compare the ZIP and registry hashes on both boots, check first login, and repeat exploration under comparable host memory pressure. Reproduce the five-tick belt connector cooldown under low TPS. The first two rigs reported all eight belts, the third reported five, and the remaining seven reported none. The single-factory profile measured 5.19 ms/tick for Create, 1.44 for Sophisticated Backpacks and 0.78 for Epic Knights. Stationary mob presentation and factory movement remain the largest identified post-join network costs. The 33rd archive, Waystones, requires the private host's follower-aware dimension travel table. The paired-player-slots interface is now present. Run the capacity matrix separately from exploration.

The standalone measurement branch is `sol/perf-harness`. The rebased prototypes are on `sol/perf-candidate` and `sol/perf-engine`. The engine changes need verification and merge before the public pack pointer moves.
