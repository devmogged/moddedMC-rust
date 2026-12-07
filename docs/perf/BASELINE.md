# Performance baseline

The starting source is `e86c4c71df4a662bcc0e4d115b03075a4f76456a` in moddedMC-rust and `0cffda3cdb54c1c1bdd241cad2fe538a3b55d5b2` in mmc-engine. Keep this source pair for before/after comparisons and record the SHA-256 of every server, bot and mod archive used. See [status](STATUS.md) for the target measurements.

## Run a case

Build the optimized server and the bot from `engine/` through the shared build gate. Use the current benchmark bot for both servers and stage the same mod archives for every repeat of a BUJA case.

```powershell
& 'N:\git repos\moddedMC-rust\.wt\build.ps1' -Command cargo -Rest @('build', '--locked', '--profile', 'pack', '-p', 'pack-dev', '-p', 'moddedmc-bot')
```

From the repository root, pass the absolute paths of those binaries, the source commit of the server and the directory of staged `.mmc` files. The official 26.3 bundler can be downloaded from the [Mojang version manifest](https://piston-meta.mojang.com/mc/game/version_manifest_v2.json) and stored outside the tracked source. Use a Java 25 or later executable, with the same JVM and heap settings for every vanilla run.

```powershell
$case = 'tests/bench/perf-explore.txt'
$base = 'e86c4c71df4a662bcc0e4d115b03075a4f76456a'
scripts/perf.ps1 -Scenario $case -Server $server -ServerCommit $base -BotExe $bot -ModsDirectory $mods -Port 26710
scripts/perf.ps1 -Scenario $case -JavaExe $java -VanillaJar $jar -BotExe $bot -Port 26712
```

Both commands default to seed `20261126`, view and simulation distance 10, and a compression threshold of 256 bytes. The explorer follows a fixed heading for ten minutes. The start and end positions must be in fresh terrain on the same planned route. Use `tests/bench/perf-idle.txt` for cold boot and idle without a player. Omitting `-ModsDirectory` runs a separate vanilla-mechanics Rust benchmark. Keep one measured server active at a time and record other machine load. Repeat the candidates around the capacity boundary and report each run.

Use the existing Create windmill, factory and train cases under `tests/bench/` with their `.mmc` paths staged. The equivalent Java Create server needs a client that supports its loader and protocol. Vanilla 26.3 can run the shared vanilla-mechanics workloads.

Generate `create-windmills`, `create-factories`, or `create-trains` with `new-perf-scenario.ps1 -Count 10` or `-Count 100` to repeat the existing rig and setup assertions at distinct coordinates. Pass Create in `-ModsDirectory`. Each rig is force-loaded. Traffic counts reflect the one viewer near the final rig, while tick statistics include all rigs.

```powershell
$case = scripts/new-perf-scenario.ps1 -Workload tnt -Count 30000
scripts/perf.ps1 -Scenario $case -JavaExe $java -VanillaJar $jar -Port 26712
```

`new-perf-scenario.ps1` also accepts `items`, `mobs`, `hoppers`, `redstone`, `bots`, and `chunks`. Use the same count for both servers. The TNT count is the burst size, `items` and `mobs` count entities, `hoppers` counts hopper blocks, and `redstone` counts observer pairs. The chunk sweep times when all explicitly requested chunks are loaded. Tick safety alone misses an isolated TNT spike, so inspect its maximum tick time as well.

## Recorded metrics

Each run writes `inputs.json`, `measurements.jsonl`, `scenario.log`, and `summary.json` in `run/perf/`. Stop and preserve logs for failed runs. Keep raw evidence outside tracked source and remove disposable benchmark worlds after recording their results.

- RSS is the server process's Windows working set. The steady value is the median of the last 60 one-second samples in a window. Peak RSS is the operating system's process high-water mark up to shutdown. Startup is measured from process launch to the ready log. Join is measured from TCP connection start through the initial position acknowledgement. Resource-pack HTTP transfers are included in join duration.
- TPS is the change in world game time divided by elapsed wall time. The Rust process emits its existing 100-tick work-time statistics. Vanilla reports the latest 100 samples with `tick query` at five-second intervals. Each row describes its own window. For 100 samples, vanilla's P99 index is the maximum. The results do not reconstruct one percentile for the entire run.
- Traffic deltas count received play frames, including Minecraft framing and negotiated compression, and name packets with the pinned protocol table. Login/configuration wire bytes are captured separately in the join record. HTTP resource-pack bytes and lower-layer TCP/IP headers are outside the play-frame count.
- World bytes are file lengths after a graceful save and shutdown. The summary distinguishes terrain, entities, POI and other files. Build `-p moddedmc-harness` with the same profile and pass `-HarnessExe` to include the region record counts and logical NBT bytes for block states, light, heightmaps, block entities, entities, and POI. Terrain tags are measured after decoding because several categories share a compressed terrain record.
- Build `-p pack-dev --features perf-allocations` for a separate diagnostic run. It reports successful allocation and reallocation requests per tick, requested bytes and live bytes from the Rust server allocator. Native mod DLLs manage their own allocations. Use an OS heap trace to attribute allocations across modules and repeat headline timings with the regular binary.

## Harness probes

Windows 11, Intel Core i9-13900HX, 32 logical CPUs. Mojang 26.3 bundler SHA-256 `d052f14d7a173734fba553711e5b570162e2f2a313267ee31a21b975a679be64`. The following runs validate the harness and were taken while the baseline Rust build was active.

| Vanilla probe | Observed result |
| --- | --- |
| Fresh idle, 15-second warmup and a 60-second sample | Ready 9.70 s, steady working set 625,440,768 bytes, peak 840,314,880 bytes, 19.99 TPS. Eleven complete timing reports, 0.2–3.2 ms P99 across those reports. Saved world 2,301,335 bytes. |
| Four-chunk sweep at `(4096, 4096)` | Datapack setup and all four loaded-chunk checks passed. |
| Four persisted item entities | The Java fixture summoned and counted four entities and sampled 60 seconds. |
| 15-second exploration | 2,451,648 play bytes. Chunk and light frames accounted for 2,336,143 bytes. |

The pinned Rust server SHA-256 was `d29807dc7d0ee9b977ad5d60f8a582a95b25af51a9b4aa7d8776273e42ba32f6`. The benchmark bot SHA-256 was `bca3e016cb7d309220c67172713a67e4a8683766dc72861e8f2b5fba8a695889` for both exploration probes. Rust with no mods passed the same 15-second smoke case.

The first full archive staging attempt loaded 28 of 33 packages. Two Create add-ons started ahead of their dependency, Alex's Mobs and Small Ships failed registration, and the staged Waystones archive requested a host interface absent at the pinned commit. The partial pack became ready in 111.44 s and hit 1,602,707,456 bytes peak working set by 355 seconds of exploration. The server subsequently timed out the bot. This failed attempt is evidence of current load and registration problems. The full-pack comparison remains open.
