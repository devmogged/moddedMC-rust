# Performance status

[Baseline procedure and evidence](BASELINE.md)

| Target | Starting point | Current | Vanilla 26.3 reference |
| --- | --- | --- | --- |
| Server process to ready within 20 ms without mods and 30 ms with BUJA | 173.54 s for a fresh run with 32 BUJA archives and allocation diagnostics | Five empty-mod boot pairs had medians of 97.43 / 94.69 ms fresh / restart. With 32 archives the registry change took 25.32 / 9.63 s fresh / restart (three-pair medians), with 635 MB median peak working set across boot pairs. Three comparison pairs took 24.76 / 15.11 s and peaked at 901 MB. | Java five-pair medians 10.05 / 8.22 s. Upstream Pumpkin medians 57.89 / 104.68 ms. |
| Full BUJA working set of 200–400 MB, one explorer for ten minutes at view distance 10 | 28 of 33 staged archives loaded. The route timed out after reaching 1.60 GB peak. | Wave 5: 32 archives with companion flags 4095 completed the route at 20.001 TPS; 357.4 MB idle, 671.3 MB steady, 683.7 MB peak RSS (326.0 / 611.3 MB idle / steady private), down from 446 / 850 / 906 MB RSS. | 732 MB idle, 1.69 GB steady, 1.70 GB peak over the full route |
| Wire traffic at 5–10% of starting traffic, by player and packet type | The starting archive set failed to complete exploration. The first completed asset-only run recorded 5.08 MB/min. | Wave 5: 75,767 B/min stationary (9.01% of earlier 841 KB/min), 356,376 B/min active Create factory (9.35% of earlier 3.81 MB/min), and 2.43 MB/min exploring (45.3% less than vanilla Java, 61.4% less than earlier flags-127 moddedMC). Stationary/factory comparisons use earlier moddedMC, not vanilla. | 4.44 MB/min over the full route, with 94.7% from chunk and light packets |
| Reduce the first resource-pack download and reuse it on reconnect | 56,166,772 HTTP body bytes | 28,696,395 bytes with gzip, down 48.9%. The 26.3 client verified the original ZIP and downloaded zero pack bytes on reconnect after restart. | Pack-specific |
| World footprint at most 10% of matched Anvil, with lossless import/export | 1.86 MB Pump, 23.7% of Anvil. Existing import/export lost the barrel block state on Java reload. Lossless v1 subsequently used 2.44 MB (31.1%). | Pump v2: 757,170 B (9.65% of 7,847,513 B Anvil); all 1,697 decoded region records matched SHA-256 after export and stock Java 26.3 reloaded the world and verified saved edits. | 7.85 MB, 1,685 terrain chunks with edits |
| Sustain 20 TPS and p99 below 50 ms at 100× vanilla's load | Fixture smoke tests in progress | Wave 5 exploration with 32 archives averaged 20.001 TPS (8.62 ms mean; max window p99 111.20 ms, 24/119 windows at least 50 ms); settled and single-factory runs had no windows at least 50 ms. The earlier ten-factory setup failed 126 checks and the incomplete build ran at 9.35 TPS; a passing full-factory capacity boundary is pending. See lag-machine results below and [#2811](https://github.com/devmogged/moddedMC-rust/pull/2811) for scaled entity candidate benchmarks. | Exploration averaged 20.00 TPS. 10 of 119 p99 windows reached 50 ms. Idle and four-chunk probes passed. |
| Chunk generation at 5Ã— vanilla throughput | Matched sweep pending | Baseline measurement in progress | Four-chunk generation probe passed |
| Render terrain out to a radius of 2,048 chunks | Pinned Pumpkin's chunk offset lookup stops at 32 chunks and Java client settings encode the distance in one signed byte | Newly requested. Verify with the official 26.3 client and shipped companion at the target radius while measuring server memory, traffic and TPS. | Stock Java chunk streaming is the near-distance reference |

The Wave 5 candidate results above are recorded with exact artifact hashes, run identifiers and client-check scope in [BASELINE.md](BASELINE.md#wave-5-measurements-intel-core-i9-13900hx-32-logical-cpus). The implementation merged in [mmc-engine#127](https://github.com/devmogged/mmc-engine/pull/127); these are recorded measurements, not a fresh rerun of the current pack. The full-pack warm startup candidate reached about 1.3–1.4 s ([#2507](https://github.com/devmogged/moddedMC-rust/issues/2507)); the published restart figures are 1.5 s with 32 mods and 95 ms without mods. Wave 5 also measured 8,192 active hoppers at 2.44–3.20 ms/tick and 10,000 TNT at a 247.94 ms worst tick (previously 13,003 ms).

## Lag-machine capacity baselines (#2508)

Measured on Windows 11, Intel Core i7-12700H (14C/20T), seed `20261126`, view and simulation distance 10, 60-second window with one stationary bot (`pack-dev` commit `2c7189c5d`, engine `082231936`, no mods vs Vanilla 26.3 on Temurin 25.0.5 `-Xmx4G`). Limit is the highest scale holding 20 TPS with median window p99 below 50 ms.

| Scenario | 1x moddedMC (TPS / mean / p95 / p99 med / max, RSS, wire) | moddedMC limit | 1x Vanilla 26.3 (TPS / mean / p95 / p99 med / max, RSS, wire) | Vanilla 26.3 limit | 100x target |
| --- | --- | --- | --- | --- | --- |
| `tests/bench/lag-mob-farm.txt` | 20.01 TPS, 27.5 / 37.2 / 40.1 / 64.6 ms, 306.6 MB, 779.9 KB/min | ~1x (2x: p99 med 68.4 ms) | 20.01 TPS, 14.2 / 21.0 / 30.5 / 40.1 ms, 1,578.6 MB, 462.8 KB/min | ~5x (5x: p99 med 48.1 / max 131.4 ms) | 500x |
| `tests/bench/lag-item-flood.txt` | 19.20 TPS, 46.1 / 72.3 / 100.6 / 1,234.1 ms, 350.4 MB, 8,160.3 KB/min | ~0.24x / 2.4k items (0.52x: p99 med 57.2 / max 310.1 ms) | 1.93 TPS, 301.7 / 852.9 / 1,089.3 / 1,089.3 ms, 1,344.8 MB, 1,500.7 KB/min | ~0.12x / 1.2k items (0.24x: 18.79 TPS, p99 med 72.9 ms) | 12x (120k items) |
| `tests/bench/lag-redstone-clocks.txt` | 20.01 TPS, 17.4 / 31.2 / 36.4 / 59.1 ms, 303.2 MB, 2,960.7 KB/min | ~1x (2x: p99 med 66.3 ms) | 20.00 TPS, 12.0 / 29.3 / 37.7 / 45.7 ms, 992.7 MB, 2,062.2 KB/min | ~1x (2x: p99 med 64.7 ms) | 100x |
| `tests/bench/lag-pistons.txt` | 19.99 TPS, 15.1 / 30.3 / 37.7 / 43.6 ms, 301.1 MB, 11,240.2 KB/min | ~2x (2x: p99 med 49.8 ms; 5x: 73.6 ms) | 19.99 TPS, 4.7 / 11.2 / 15.4 / 40.4 ms, 1,016.5 MB, 1,040.5 KB/min | ~5x (5x: p99 med 32.3 ms; 10x: 55.1 ms) | 500x |
| `tests/bench/lag-villagers.txt` | 19.99 TPS, 9.3 / 18.4 / 28.8 / 37.1 ms (3-run med), 324.4 MB, 892.1 KB/min | ~2x (2x: p99 med 36.7 ms; 5x: 58.9 ms) | 20.01 TPS, 10.1 / 16.8 / 25.3 / 37.7 ms (3-run med), 1,101.9 MB, 567.5 KB/min | ~2x (2x: p99 med 37.8 ms; 5x: 75.3 ms) | 200x |

### Current lag-machine results (`mmc-engine` `#126` + `#128` + `#144`, `c8b7e9372`)

Same hardware, seed `20261126`, VD/SD 10, 60-second steady window, `pack` profile, no mods (`RUST_LOG=info`).

| Scenario | Current 1x moddedMC (TPS / mean / p95 / p99 med / max, RSS, wire) | Scaled capacity (`#126` / `#128` / `#144`) | Change vs `#2508` 1x baseline |
| --- | --- | --- | --- |
| `tests/bench/lag-redstone-clocks.txt` | 20.00 TPS, 6.04 / 8.90 / 10.06 / 11.05 ms, 313.9 MB, 2,732.4 KB/min | **100x**: 20.01 TPS, 32.22 ms mean, 49.68 ms p99 med | Mean -65.3%, p99 -72.4%, limit 1x -> 100x |
| `tests/bench/lag-pistons.txt` | 20.00 TPS, 6.43 / 10.33 / 11.47 / 12.52 ms, 311.6 MB, 2,637.4 KB/min | **50x**: 20.00 TPS, 26.99 ms mean, 36.80 ms p99 med; **100x**: 19.99 TPS, 38.16 ms mean | Mean -57.4%, p99 -69.6%, wire -76.5%, limit 2x -> 50x+ |
| `tests/bench/lag-item-flood.txt` | 20.01 TPS, 16.47 / 22.20 / 23.02 / 36.23 ms, 267.4 MB, 8,072.1 KB/min | **12x (120k items + 12k XP, 100x vanilla)**: 18.41 TPS, 53.73 ms mean, 76.30 ms p99 med, 84.32 ms max, 610.1 MB RSS | Mean -64.3%, p99 -77.1%, max -97.1% (1,234.1 -> 36.23 ms), RSS -23.7% |
| `tests/bench/lag-mob-farm.txt` | 20.01 TPS, 9.10 / 13.03 / 15.50 / 16.48 ms, 241.8 MB, 988.6 KB/min | **50x (10k mobs, 10x vanilla)**: 20.00 TPS, 34.38 ms mean, 50.89 ms p99 med; **100x (20k mobs, 20x vanilla)**: 20.04 TPS, 45.19 ms mean, 73.65 ms p99 med, 79.12 ms max, 1,396.8 MB RSS | Mean -66.9%, p99 -61.3%, max -74.5%, limit 1x -> 50x+ (20 TPS at 100x) |
| `tests/bench/lag-villagers.txt` | 20.01 TPS, 5.72 / 10.71 / 14.74 / 21.79 ms, 234.3 MB, 1,124.1 KB/min | **25x (2.5k villagers, 12.5x vanilla)**: 20.01 TPS, 28.31 ms mean, 44.81 ms p99 med; **50x (5k villagers, 25x vanilla)**: 20.01 TPS, 40.35 ms mean, 67.59 ms p99 med, 79.82 ms max, 855.7 MB RSS | Mean -38.5%, p99 -48.8%, max -41.3%, limit 2x -> 25x+ (20 TPS at 50x) |

Since these runs, the pinned engine also has [mmc-engine#160](https://github.com/devmogged/mmc-engine/pull/160) and [#164](https://github.com/devmogged/mmc-engine/pull/164) (12-09), which cut merge-tick p99 after parallel islands and pack tiny islands into bounded tick groups. On the 4-vCPU CI perf gate (item flood, A/B against the previous engine) #164 measured tick mean -16.4%, p99 -21.6% and CPU -11.1%; slow-tick island counts fell from thousands to at most 16. The scaled results above have not been rerun on that engine yet.

Measurements so far use default gameplay behavior. Preset comparisons are pending.

The network target applies during play after the initial connection and resource-pack download. Compare settled play, exploration and active factory traffic in bytes per player per minute. Track one-second p95 and peak rates alongside those averages.

The extended render distance is separate from simulation distance and from the view-distance-10 benchmarks. A radius of 2,048 chunks reaches 32,768 blocks from the player and covers about 13.2 million chunk positions in a circle. Measure a distance-dependent terrain representation before considering full-detail chunk streaming at that radius.

## Resume point

The latest 32-archive cave run passed at seed 20261126 and view distance 10. It measured 948 MB steady and 1.42 GB peak RSS. The official client resolved radrock, underweed and amber. The official client matched the north-facing chiseled limestone display and observed its removal and re-creation after replacing the block. The pack-wide diagnostics step still reports missing model references. At the gzip-cache checkpoint the host passed 392 tests with 22 ignored and its all-targets Clippy check passed. The companion suite passed after updating the capability-byte regression. The bot previously passed 14 tests. Its benchmark-module Clippy findings and the engine spawn-cap regression remain open.

The registry comparison used three boot pairs per binary. Both produced the same archive and registry hashes. Repeat the ten-minute exploration with the registry change. At six TPS, waiting six server ticks after selecting the first shaft produced a belt. The three-factory fixture then built all 24 belts and produced ingots in all three rigs. Its first motor readiness assertion still timed out, so the run does not establish capacity. Repeat the scaled fixture with its longer motor readiness deadline. The single-factory profile measured 5.19 ms/tick for Create, 1.44 for Sophisticated Backpacks and 0.78 for Epic Knights. Stationary mob presentation and factory movement remain the largest identified post-join network costs. The 33rd archive, Waystones, requires the private host's follower-aware dimension travel table. The paired-player-slots interface is now present. Run the capacity matrix separately from exploration.

The graphical gzip run passed all 30 steps. A frozen-world assertion immediately after reconnect had observed zero limestone displays. With 40 server ticks after reconnect the client observed the expected display. The screenshot shows a plain tan face on this limited asset fixture. Pack-wide model diagnostics and release-art comparison remain open.

The standalone measurement branch is `sol/perf-harness`. The rebased prototypes are on `sol/perf-candidate` and `sol/perf-engine`. The engine changes need verification and merge before the public pack pointer moves.
