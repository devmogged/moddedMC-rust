# Performance baseline

The starting source is `e86c4c71df4a662bcc0e4d115b03075a4f76456a` in moddedMC-rust and `0cffda3cdb54c1c1bdd241cad2fe538a3b55d5b2` in mmc-engine. Keep this source pair for before/after comparisons and record the SHA-256 of every server, bot and mod archive used. See [status](STATUS.md) for the target measurements.

## Recent measurements on Pages

The [Performance table](https://devmogged.github.io/moddedMC-rust/#performance) opens on one idle player without mods.
Select a workload to see all its metrics in one table. Each row shows vanilla Java 26.3,
the latest measured main, main just **before** the last ten merged PRs labelled `perf`,
and the change between the two Rust builds. The [selector](../../scripts/perf_reference.py) follows the first parents of the measured
commit, counts labelled PRs merged into main and takes the first parent of the tenth. It ignores
the number of pushes, the PR titles and the number of benchmark runs. **How we measured this** links all ten PRs.

Each run builds both revisions with their own pinned engine, SDK and mod archives. The same
bot, scenarios, seed and view distances drive all three servers on one machine, one server at
a time. A fresh start measures launch to ready in an empty directory. A restart repeats this in
the same directory with the saved world and caches. Java gets a bundler warmup before timing.
For modded workloads the Java column shows the same scenario without mods where possible.
Vanilla cannot run Create machines. A dash marks missing or invalid measurements.
An incomplete pack invalidates that workload even if the server reported ready.

Change always uses `100 × (main − earlier main) / earlier main`. The smaller number underneath
is the difference in the metric's own units. CPU use shows percentage points. If the earlier
value is zero, only the absolute difference is shown. Each change uses the unrounded readings.
A lower time or memory reading is better. The target is 20 ticks per second.

Startup uses five fresh and restart pairs for the unmodded, Create and full-pack tests.
The table shows their medians. **How we measured this** lists the individual timings.
One invalid pair excludes that server's startup result. Each other mod has one pair.
Each gameplay result comes from one trial, so small differences need repeats.

Gameplay windows last the same number of real seconds on all three servers. When a server
falls below 20 TPS, it advances fewer game ticks. Item merging, spawning and other game
events can then leave different numbers of entities. Select **Item flood · 60 s** or
**Mob farm** to check the final counts alongside TPS, CPU and memory. A tick-time ratio
alone does not measure how long each server takes to finish the same amount of work.

The [suite](../../.github/workflows/perf-suite.yml) writes the measured revisions, artifact
digests, ten merges, Java version and workloads to [the history branch](https://github.com/devmogged/moddedMC-rust/blob/perf-history/history.jsonl).
The `perf-suite-evidence` artifact keeps inputs, logs and samples for 14 days. The suite is
scheduled daily at 3 PM India time (09:30 UTC) and includes individual mods with their
dependencies. Manual runs can opt in to those tests. A `perf` label affects build selection.
The table uses the newest matching run
for each workload. The date and commits change with it. A job that omits individual mods
leaves their last measured run available. Earlier single-build suites and [recorded experiments](../perf.json)
keep their original settings. They cannot supply a missing Java or earlier-main value.

Before starting, the suite checks that the current tip of `main` passed the CI push workflow.
If CI is pending or failed, the request waits without occupying a benchmark runner. The
[resume workflow](../../.github/workflows/perf-resume.yml) retries the latest deferred
request when CI passes on `main`. The suite rechecks the tip and pins the passing commit.
Later merges do not start new comparisons. The completed run updates the history branch,
which the Progress site reads to publish the table and README graphic.

The suite prefers a 16-vCPU Ubuntu 24.04 x64 runner on Blacksmith. Set the organization's
[GitHub Actions spend limit](https://docs.blacksmith.sh/blacksmith-administration/spend-limits)
to **$0** with **Block new work** to stay within the free allowance. If Blacksmith rejects
the job before its first step, the comparison runs on GitHub's standard Ubuntu runner. Once a
benchmark starts, its failures are reported on that machine. Publishing and PR checks stay
on GitHub. To use GitHub directly, clear the Blacksmith option in
[Run workflow](https://github.com/devmogged/moddedMC-rust/actions/workflows/perf-suite.yml).

### Three-way comparison

The December 15, 2026 comparison started at 18:02 UTC on a Windows 11 machine with an
Intel Core i7-12700H and 20 logical processors. It used the `pack` profile, seed `20261126`,
view and simulation distance 10, and a single headless bot build. The Windows desktop was
in use, so treat small changes with caution. The [measurement ledger](../perf.json) records
the server, bot, Java jar, asset jar and mod archive hashes with the results.

| Server | Source | Engine or runtime |
| --- | --- | --- |
| Vanilla Java | Minecraft 26.3, no mods | Temurin 25.0.5+8, 256 MiB initial heap and 4 GiB maximum |
| Main | [90d4029fe](https://github.com/devmogged/moddedMC-rust/commit/90d4029fe56272dcebb22df09a29fe5ce053c8c1) | [bf43ed9fd](https://github.com/devmogged/mmc-engine/commit/bf43ed9fdafcd4ff56dd01f5180293bd9d977375) |
| Ten perf merges earlier | [edf01b04e](https://github.com/devmogged/moddedMC-rust/commit/edf01b04e13c43eb2ce00e09a5bea5e7cea39ee8) | [4042d220e](https://github.com/devmogged/mmc-engine/commit/4042d220e41d80a66e8b476a6bc30579a95523b5) |

The initial sweep began on December 15. Four more startup pairs per setup and two full-pack
exploration workloads on the same machine followed on December 16. The [ledger](../perf.json)
lists the date and the benchmark script revision for each pass.

The ten qualifying merges were #3647, #3577, #3559, #3401, #3400, #3399, #3398, #3397,
#3396 and #3395. The Rust builds each had 33 native mods. Java supplies unmodded context
for startup, idle and exploration. It has no results for the Create machines.

Mean tick time averages the reported sample means. The percentile columns use the median
of the reported percentiles across samples. A 50 ms tick is the budget for 20 TPS.
Steady memory is the median resident memory of the final 60 samples. Peak memory includes
startup. CPU use counts 100% per fully occupied core. Traffic is averaged across players.
The workload menu includes startup, idle, exploration, stress tests, Create machines and individual mods.

Each server started the 60-second item flood with 10,000 items and 1,000 XP orbs.
Java averaged 5.40 TPS and ended with 8,750 items. Both Rust servers averaged about
20 TPS and ended with 6,250 items. The original probe parser read one form of the count
reply as a single success. The ledger uses the actual counts in the original server logs.
The comparison is a fixed-time stress test. It cannot establish an equal-work speedup.

The first full-pack test with five explorers produced only 66 ticks in 90 seconds on
`edf01b04e`. Its only 100-tick report overlapped warmup. With ten explorers the same
server timed out during shutdown. The [ledger](../perf.json) preserves both attempts under
**Full pack, first multi-player tests**. For both multiplayer pack tests we collect
individual Rust tick timings, skip the tick that may overlap warmup and use groups of
100 ticks. If there is no full group we use the available ticks and report their count.
The 60-second shutdown check still applies. Both Rust builds missed a ten-second bot
acknowledgement during a later ten-player setup. We excluded those attempts, switched
the benchmark to drain each bot's output directly and repeated the test with the same
checks, server binaries, bot and mod archives.

The table counts warning and error lines separately from failed tests. In this Windows
run the earlier pack logged a missing Saints Dragons jigsaw during world generation.
Some individual mod runs logged an unsuccessful Bedrock key lookup. The required
Java Edition bot checks and mod registration checks passed in the retained cases.

The earlier Linux runs [49545091048](https://github.com/devmogged/moddedMC-rust/actions/runs/49545091048)
and [49406960988](https://github.com/devmogged/moddedMC-rust/actions/runs/49406960988)
excluded all six full-pack workloads for one reason. [Quark registration failed](https://github.com/devmogged/moddedMC-rust/issues/3645),
leaving 32 of 33 mods loaded. Those timings cannot represent the full pack.
After [the registration fix](https://github.com/devmogged/moddedMC-rust/pull/3657),
[all six full-pack tests passed on Linux](https://github.com/devmogged/moddedMC-rust/actions/runs/49673833644).
The older SDK compared callback addresses across code generation units.
The [Linux diagnostic](https://github.com/devmogged/moddedMC-rust/actions/runs/49631958475)
reproduced the failure and confirmed registration with one code generation unit.
CI builds both sets of mods that way so it can test older revisions. Both servers
keep their original `pack` profiles.

### Pull request checks

The [performance gate](../../.github/workflows/perf-gate.yml) publishes the final
medians from successful A/B runs of [the CI item flood](../../tests/bench/ci-perf-gate.txt).
Each comparison uses two or four interleaved pairs on one runner, with no mods.
The workload includes first join, chunk streaming, 10,000 dropped items and
1,000 XP orbs. Compare each candidate with its own base. Runner speed can vary
between jobs. The two builds in a pair are both Rust servers.

The [Pages build](../../.github/workflows/pages.yml) checks the 20 most recent
sample artifacts and publishes up to eight merged revisions in `perf-latest.json`.
Each record links to its run. `sha` is the tested merge candidate, `base_sha`
is its first parent and `merged_sha` is the commit that landed on main.
The feed skips same-build noise checks, fork submissions, unmerged changes
and outdated PR revisions. A missing feed or empty list means no recent
verified sample was available. The raw feed remains linked under **How we measured this**.
These two-build checks never supply the Java or ten-merge columns.

## Run a case

Build the optimized server and the bot from `engine/` through the shared build gate. Use the current benchmark bot for both servers and stage the same mod archives for every repeat of a BUJA case.

```powershell
& 'N:\git repos\moddedMC-rust\.wt\build.ps1' -Command cargo -Rest @('build', '--locked', '--profile', 'pack', '-p', 'pack-dev', '-p', 'moddedmc-bot')
```

From the repository root, pass the absolute paths of those binaries, the source commit of the server and the directory of staged `.mmc` files. The official 26.3 bundler can be downloaded from the [Mojang version manifest](https://piston-meta.mojang.com/mc/game/version_manifest_v2.json) and stored outside the tracked source. Use a Java 25 or later executable, with the same JVM and heap settings for every vanilla run. The bundler reuses its extracted files in `META-INF` beside the jar. Run a warmup before recording timed Java comparisons.

```powershell
$case = 'tests/bench/perf-explore.txt'
$base = 'e86c4c71df4a662bcc0e4d115b03075a4f76456a'
scripts/perf.ps1 -Scenario $case -Server $server -ServerCommit $base -BotExe $bot -ModsDirectory $mods -Port 26710
scripts/perf.ps1 -Scenario $case -JavaExe $java -VanillaJar $jar -BotExe $bot -Port 26712
```

Both commands default to seed `20261126`, view and simulation distance 10, and a compression threshold of 256 bytes. The explorer follows a fixed heading for ten minutes. The start and end positions must be in fresh terrain on the same planned route. Use `tests/bench/perf-idle.txt` for cold boot and idle without a player. Omitting `-ModsDirectory` runs a separate vanilla-mechanics Rust benchmark. Keep one measured server active at a time and record other machine load. Repeat the candidates around the capacity boundary and report each run.

Use `tests/bench/perf-settled.txt` for traffic with one stationary player after join and the initial chunk stream. Keep this result alongside exploration and active factory traffic. Check cold joins and reconnects with the shipped companion separately because the benchmark bot fetches the offered ZIP on each join.

Use the existing Create windmill, factory and train cases under `tests/bench/` with their `.mmc` paths staged. The equivalent Java Create server needs a client that supports its loader and protocol. Vanilla 26.3 can run the shared vanilla-mechanics workloads.

Generate `create-windmills`, `create-factories`, or `create-trains` with `new-perf-scenario.ps1 -Count 10` or `-Count 100` to repeat the existing rig and setup assertions at distinct coordinates. Pass Create in `-ModsDirectory`. Each rig is force-loaded. Traffic counts reflect the one viewer near the final rig, while tick statistics include all rigs.

```powershell
$case = scripts/new-perf-scenario.ps1 -Workload tnt -Count 30000
scripts/perf.ps1 -Scenario $case -JavaExe $java -VanillaJar $jar -Port 26712
```

`new-perf-scenario.ps1` also accepts `items`, `mobs`, `hoppers`, `redstone`, `bots`, and `chunks`. Use the same count for both servers. The TNT count is the burst size, `items` and `mobs` count entities, `hoppers` counts hopper blocks, and `redstone` counts observer pairs. The chunk sweep times when all explicitly requested chunks are loaded. Tick safety alone misses an isolated TNT spike, so inspect its maximum tick time as well.

## Recorded metrics

Each run writes `inputs.json`, `measurements.jsonl`, `scenario.log`, and `summary.json` in `run/perf/`. Stop and preserve logs for failed runs. Keep raw evidence outside tracked source and remove disposable benchmark worlds after recording their results.

- RSS is the server process's Windows working set. The steady value is the median of the last 60 one-second samples in a window. Peak RSS is the operating system's process high-water mark through the last sample before the stop command. Startup is measured from process launch to the ready log. Join is measured from TCP connection start through the initial position acknowledgement. Resource-pack HTTP transfers are included in join duration.
- TPS is the change in world game time divided by elapsed wall time. The Rust process emits 100-tick work-time statistics. Each complete Rust timing window includes the mean milliseconds per server tick spent in each native mod's world-tick callback and in the host's block-display renderer, summed across worlds. Vanilla reports the latest 100 samples with `tick query` at five-second intervals. The harness uses Java 26.3's zero-based percentile indices, so the P99 of 100 samples is the highest sample. The results do not reconstruct one percentile for the entire run.
- Traffic deltas count received play frames, including Minecraft framing and negotiated compression, and name packets with the pinned protocol table. Pass `-Companion` and use the same capability flags on both sides of a comparison. The play summary includes bytes per minute and p95 and peak bytes per second across complete one-second buckets, including idle buckets. Join records report Minecraft TCP bytes and downloaded resource-pack body bytes separately. The play-frame count excludes HTTP and TCP/IP headers.
- World bytes are file lengths after a graceful save and shutdown. The summary distinguishes terrain, entities, POI and other files. Build `-p moddedmc-harness` with the same profile and pass `-HarnessExe` to include the region record counts and logical NBT bytes for block states, light, heightmaps, block entities, entities, and POI. Terrain tags are measured after decoding because several categories share a compressed terrain record.
- Build `-p pack-dev --features perf-allocations` for a separate diagnostic run. It reports successful allocation and reallocation requests per tick, requested bytes and live bytes from the Rust server allocator. Native mod DLLs manage their own allocations. Use an OS heap trace to attribute allocations across modules and repeat headline timings with the regular binary.

## Harness probes

Windows 11, Intel Core i9-13900HX, 32 logical CPUs. Mojang 26.3 bundler SHA-256 `d052f14d7a173734fba553711e5b570162e2f2a313267ee31a21b975a679be64`. The following runs validate the harness and were taken while the baseline Rust build was active.

| Vanilla probe | Observed result |
| --- | --- |
| Fresh idle, 15-second warmup and a 60-second sample | Ready 9.70 s, steady working set 625,440,768 bytes, peak 840,314,880 bytes, 19.99 TPS. Eleven complete timing reports, 0.2â€“3.2 ms P99 across those reports. Saved world 2,301,335 bytes. |
| Four-chunk sweep at `(4096, 4096)` | Datapack setup and all four loaded-chunk checks passed. |
| Four persisted item entities | The Java fixture summoned and counted four entities and sampled 60 seconds. |
| 15-second exploration | 2,451,648 play bytes. Chunk and light frames accounted for 2,336,143 bytes. |

The pinned Rust server SHA-256 was `d29807dc7d0ee9b977ad5d60f8a582a95b25af51a9b4aa7d8776273e42ba32f6`. The benchmark bot SHA-256 was `bca3e016cb7d309220c67172713a67e4a8683766dc72861e8f2b5fba8a695889` for both exploration probes. Rust with no mods passed the same 15-second smoke case.

The first full archive staging attempt loaded 28 of 33 packages. Two Create add-ons started ahead of their dependency, Alex's Mobs and Small Ships failed registration, and the staged Waystones archive requested a host interface absent at the pinned commit. The partial pack became ready in 111.44 s and hit 1,602,707,456 bytes peak working set by 355 seconds of exploration. The server subsequently timed out the bot. This failed attempt is evidence of current load and registration problems. The full-pack comparison remains open.

## Ten-minute exploration

| Server | Boot | Join | Idle working set | Steady exploration | Peak working set | Play bytes/min |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| Stock Java 26.3 | 7.87 s | 1.61 s | 623,104,000 B | 1,412,552,704 B | 1,416,384,512 B | 4,671,431 |
| Rust with 32 compatible BUJA archives | 77.37 s | 0.32 s | 785,440,768 B | Incomplete | 1,800,945,664 B | Incomplete |
| Rust with the terrain carrier and registry changes, allocation diagnostics enabled | 89.13 s | 0.33 s | 474,923,008 B | 985,405,440 B | 1,039,638,528 B | 5,075,733 |
| Rust with 32 BUJA archives and companion capability flags 127, allocation diagnostics enabled | 173.54 s | 0.43 s | 478,220,288 B | 948,221,952 B | 967,401,472 B | 6,349,641 |
| Stock Java 26.3, repeated immediately after the companion run and a short JVM warmup | 9.57 s | 2.15 s | 732,258,304 B | 1,690,136,576 B | 1,696,555,008 B | 4,439,262 |

Java completed the route at `(10002.53, 270, 4096.5)` and sustained 20.00 TPS. Across 119 measured windows, p99 ranged from 5.7 to 71.4 ms. Of 46,716,110 play bytes, 41,153,196 were `level_chunk_with_light` and 2,995,510 were `light_update`. The run overlapped an instrumented build, so repeat it on an idle machine for head-to-head timing. Java executable SHA-256 `f961fb8db73c7c546821bc6d30fdaa8ce2458da460a5e75e2c39189cd107e6ba`.

The 32-archive Rust run used source `35614240721f4d21ba576e545c989c48744c8551` and server SHA-256 `2397c714378c2f5f647f85127dfde200c63e90b4a34ed70ee5d6e1a6ccaa344b`. Both runs used bot SHA-256 `13286b81c746cca74c15afcba95ed09e83a2057148c194e7b2da3bdac04922cb`. Waystones could not register in the separate 33-archive attempt. The 32-archive run stopped producing tick reports around 310 seconds, while the last reported loaded chunk count was 750. The bot disconnected by 371 seconds. A replay starting at `(6615.04, 270, 4096.5)` also timed out. A debugger snapshot during the replay showed the server ticker in the content host's display-entity spawn path.

An instrumented replay completed its 110-second window but advanced only nine blocks. At 750 loaded chunks, the entity count grew from 1,052 to 2,951 while the display count stayed near 111. The last complete window requested 87,611 allocations and 10.22 MB per tick, with a 524.15 ms maximum tick. The saved entity regions contained 6,569 Alex's Mobs cockroaches, represented as rabbits on the wire. The port places them in the ambient spawn pool. The pinned engine charges their carrier's creature cap, leaving room in the ambient pool to keep spawning them. Debugger samples also caught full-world Epic Knights and Sophisticated Backpacks entity queries. Instrumented binary SHA-256 `eddeae9244790809f51ec519c1b580873d81e4bae9c2464103d548814953ccf7`.

A fresh rerun with logical spawn caps, cheaper entity queries and disk-backed resource-pack delivery still timed out at 371 seconds. Idle working set was 712,585,216 bytes and peak working set was 1,705,234,432 bytes. The render counter reached 90,329 entities at tick 6,677, with 21,168 new displays created in that tick alone. Almost every sampled display position contained `alexscaves:radrock`; the others contained `alexscaves:radrock_uranium_ore`. Three independent stacks showed repeated entity-list copies in the display spawn path. Instrumented binary SHA-256 `12297c28d344809c56a76d9f708ee8b80436eb86deca1c03f68601a05e3b6bba`.

The same binary passed all 60 steps of `tests/client/create/wide-state-wall.txt` with the official 26.3 companion client. The resource pack loaded on join and restart. The client resolved the cut andesite wall model after waterlogging, moving away and coming back, and restarting. The post-restart screenshot showed water flowing around the textured wall. The client logged zero rendering or resource-reload errors.

A focused Toxic Caves run of the 32-archive pack reached natural radrock at `(7200, -31, 3904)` and found zero radrock item displays. The 30-second window averaged 8.33 TPS with a 1,233,655,808-byte steady working set. The renderer copied 6,873,259 tracked positions each tick to service 63 displays. Late sample ticks spent about 60?80 ms in that render phase. The instrumented server SHA-256 was `19ffefbbc3adf6b8d670a4bc15830636657bdb151756ac8644aa98a954e8521f`. Raw run `moddedmc-20261207-095648-828`.

The same binary's allocation counter measured 325,114,331 live Rust allocator bytes after mod registration, 254,804,010 after registry installation and 359,940,775 after resource-pack setup. These counters exclude native mod heaps and differ from the process working set.

The terrain carrier and registry changes also completed the ten-minute exploration at 19.999 TPS. The bot reached `(9626.36, 270, 4096.5)` and received 50,760,901 play bytes. Chunk packets made up 85.7% of the window (43,476,505 bytes across 7,935 frames). Across 119 complete timing windows, p99 ranged from 9.44 to 127.827 ms. This diagnostic run used the same binary and bot as the focused test. The bot offered asset negotiation only. Raw run `moddedmc-20261207-095845-631`.

The overlay index reduced the focused Toxic Caves run?s steady working set from 1,233,655,808 to 947,251,200 bytes and peak from 1,607,737,344 to 1,473,056,768 bytes. The 30-second window rose from 8.33 to 17.52 TPS. Its first report included a 2,579.988 ms tick during chunk loading. The next three complete measurement windows reported p99 of 10.328?16.853 ms. After the startup batch, the instrumented allocator reported about 0.67?0.76 MB requested per tick. The same radrock and display assertions passed. Server SHA-256 `810bd39456dd2ffe1055af46d57dde041a1404422671595cc2fe6d8f48a4bb83`, bot SHA-256 `744bd63c9f340eb7a3f08a42059718d45eb4dfa8bd1c028f17bc1076e3482c3e`. Raw run `moddedmc-20261207-102308-761`.

The official companion client resolved limestone, radrock, abyssmarine, guanostone, gingerbread, the radon lamp, rock candy and the directional cinder wall using the same indexed server. Inspected screenshots show the textured construction samples, including the dark radrock cube and slab. The run then failed the underweed baked-model assertion after the block fell back to the shared jukebox carrier. The first attempt lacked the original Alex?s Caves assets. The second supplied the locally held release JAR alongside Create. Its report is under `target/client-runs/b9788d1217d28e8b36b9a1332c17167b/run-000001a24f6a166b-80cef066842d40ff9c78c279de67eea0/`. Putting every explicit outline ahead of terrain reproduced the original cave failure. Radrock displayed as entities, RSS exceeded 2.03 GB by the stop attempt, and the scenario failed. That attempt is retained in raw run `moddedmc-20261207-104936-357`.

The next carrier order prioritized single-state shapes and terrain. The same cave fixture passed with zero radrock displays, 18.92 TPS, 947,965,952 bytes steady RSS and 1,424,338,944 bytes peak RSS. Three complete p99 windows ranged from 11.001 to 26.212 ms. The official companion client then resolved underweed and amber. It reached the north-facing chiseled limestone assertion and observed no baked geometry on the shared jukebox carrier. The remaining client assertions were skipped by the harness. Server source `d8979c7bc4`, engine `7ebfce9ad`, server SHA-256 `d272e9817f710b2987723c6bf83065a85abd01c930f58309fd19b6d8346a941e`. Raw run `moddedmc-20261207-105958-785`. Client report under `target/client-runs/b9788d1217d28e8b36b9a1332c17167b/run-000001a24f862aab-6fe45d363a16468794d06b834b7d4935/`.

The fallback probe moved the chiseled limestone assertion to the item-display layer and added break and replacement checks for display cleanup. The first attempt timed out during resource reload before any of those assertions ran. The same worktree passed 381 host tests and 14 bot tests in the `pack` profile after updating the jukebox fixture to use the streaming pack writer.

The retried official-client probe matched one north-facing chiseled limestone display, zero after replacing the block with air, and one after restoring it. The inspected screenshot shows the textured cube next to amber and underweed. All construction model assertions passed in this run. The final pack-wide render diagnostics assertion still reported missing model references, including `minecraft:item/barrel` and `minecraft:block/hanging_lantern`. The report is under `target/client-runs/5b2f5f06b807bcad10202bbc2ad69af0/run-000001a24fb56b2a-3b05e738cfb44961907a5d8fd7d20334/`.

The successive companion and Java runs used seed `20261126`, view and simulation distance 10, and the same bot SHA-256 `744bd63c9f340eb7a3f08a42059718d45eb4dfa8bd1c028f17bc1076e3482c3e`. The bot reached x=9706.94 on Rust and x=9645.91 on Java, and both averaged 20.00 TPS. Rust p99 ranged from 17.751 to 163.052 ms over 119 windows. Java p99 ranged from 7.4 to 163 ms over the same number of windows. The Rust bot downloaded a 56,166,915-byte resource pack before the measured play window.

Rust sent 63,499,071 play bytes, including 44,448,625 from `level_chunk_with_light` and 14,033,602 from `custom_payload`. Java sent 44,396,606 play bytes, including 39,277,159 from `level_chunk_with_light` and 2,755,529 from `light_update`. This bot build predates per-channel counters, so channel totals require a repeat. The Rust binary used source `d8979c7bc4`, engine `7ebfce9ad` and SHA-256 `d272e9817f710b2987723c6bf83065a85abd01c930f58309fd19b6d8346a941e`. Raw runs `moddedmc-20261207-121239-452` and `vanilla-20261207-122701-933`.

An offline replay of the 9,400 full chunks saved by that Rust run compared section snapshot encodings using protocol framing, compression threshold 256 and zlib level 4. Consecutive-state runs fit 41,459 of 64,970 sections and reduced the snapshot total from 11,506,173 to 7,498,824 bytes (34.8%). This corpus contains saved chunks rather than the exact packets sent to the client. The matched live comparison still needs both capability settings on the current binary.

The same saved chunks contained 190,322 materialized light arrays, 140,550 of which held one light level throughout. The engine candidate shares those 2,048-byte arrays and gives a section its own copy on mutation. Chunk packets and persistence keep the full light bytes. The memory and tick impact still need a production run.

## Process startup

The production server at `a6fc0a4d27`, engine `317000a59`, had SHA-256 `871b8af743b301a2fe021c4b368117e0d5d8e22fd10036f5196419e7b58e334c`. The timer spans the parent process's launch call to the server readiness line in its output callback. Each pair used a fresh run directory followed by a clean stop and a restart from the same directory. Fresh refers to the directory. The operating system's disk cache was left intact. Each cell is one observation.

| Installed archives | Fresh | Restart | Peak working set, fresh / restart | Raw run |
| --- | ---: | ---: | ---: | --- |
| 0 | 59.36 ms | 105.45 ms | 38.1 / 38.3 MB | `moddedmc-20261207-135113-407` |
| 32 | 132.93 s | 87.34 s | 899.7 / 900.6 MB | `moddedmc-20261207-135119-212` |

Both modded boots registered all 32 staged archives, with 13.15 s and 1.26 s respectively spent loading mods. The two resource ZIPs contained the same 98,995 names in the same order and had identical member timestamps. Only `assets/moddedmc/moddedmc/creative-v1.bin` changed. Of 101 catalog stacks, 34 had reordered components. Comparing components by ID found identical payload bytes, removal sets, stack counts and carrier item IDs. The changed catalog gave the 56.17 MB ZIP a different SHA-1 on restart.

Waystones was excluded from that pair. Running its archive alone against the same executable produced `missing required interface moddedmc:player_pair_slots version 1` and the host rejected it. Raw run `moddedmc-20261207-140554-483`.

With the same 32 archives and seed, the namespace index and canonical component order at `9e5fcfd629` took 32.37 s fresh and 29.80 s on restart. Both offered SHA-1 `3b9c54919c986448bf4ec81b13116ad4b761d94e`. All 98,995 names and all decoded creative entries matched the previous run. Server SHA-256 `2043eb3a8fdd344925f4a94975878929e7339cfbbac367724ca4fbb760bade4b`. Raw run `moddedmc-20261207-141350-181`.

The candidate at `6bd4c4e9766e` skipped absent overlay descriptor directories and reused a verified ZIP on restart. The 32-archive pair took 22.99 s fresh and 18.87 s on restart and offered the same SHA-1. ZIP creation and verification took 2,262 ms fresh and verification took 148 ms on restart. Registration took 11.69 s fresh and 1.31 s on restart. Other builds were active on the machine during these diagnostic pairs. Server SHA-256 `db325a5e5faca166b35bc78a4568a576d01159a2e74e0f2bd7df25866b99e32a`. Raw run `moddedmc-20261207-141826-456`. A separate attempt with all 33 staged archives loaded 32 on both boots. Waystones now requires a larger `moddedmc:dimension_travel` table. Raw run `moddedmc-20261207-141913-277`.

The candidate at `eb835bd161`, engine `317000a59`, took 23.73 s fresh and 10.19 s on restart. Loading 32 archives took 9.17 s and 1.55 s. Resource preparation, building and archiving together took 10.56 s and 4.13 s. Both offered the same ZIP as the previous pair, and both registry files had SHA-256 `22e536057b2d1437bfa27279cfdbf3488733d3223904378ac59f609ed1fe935e`. Peak working sets were 899.59 and 901.14 MB. A separate first-login run downloaded 56,166,772 resource bytes and reported a 0.426 s loopback join. The server returned the player's position. Server SHA-256 `9cfecfae1efb7818561988c50e822ab3601199ad9454331b3893c76fd6c5b6a8`. Raw runs `moddedmc-20261207-151957-990` and `moddedmc-20261207-152038-304`. Other builds were active.

The registry ownership change at `93766ed163` (SHA-256 `c0963321bd986fe17f8a3d5e29957b89c229d9b58fc6d73d27c94f63a3274c34`) ran three 32-archive pairs. Fresh times were 21.10, 30.35 and 25.32 s. Restart times were 13.34, 9.63 and 9.21 s. The comparison at `eb835bd161` took 23.73, 24.76 and 29.56 s fresh, then 10.19, 18.36 and 15.11 s on restart. Median peak working set across each pair fell from 900.88 MB to 634.88 MB. All six pairs offered ZIP SHA-1 `3b9c54919c986448bf4ec81b13116ad4b761d94e`. The saved registries matched the SHA-256 above. The new build joined and confirmed the player position in a separate run (339 ms loopback, 56,166,772 resource bytes). Sources are the earlier pair and `moddedmc-20261207-154138-211` through `moddedmc-20261207-154520-718`.

### Unmodified reference binaries

The same Windows machine ran the published upstream Pumpkin 26.3 x64 release, our production candidate without archives, and the Mojang 26.3 server. All used the boot scenario, seed 20261126 and view and simulation distance 10. The two Rust binaries ran five pairs each in alternating order. Java ran one pair initially and four more later on the same machine. Other builds shared the machine. Times below are measured from the process launch call.

| Server | Fresh median (range) | Restart median (range) |
| --- | ---: | ---: |
| Upstream Pumpkin 0.2.2+26.3-26.60 | 57.89 ms (35.84â€“73.15) | 104.68 ms (100.10â€“120.16) |
| Our candidate, empty mods directory | 97.43 ms (74.64â€“118.00) | 94.69 ms (40.00â€“101.75) |
| Java 26.3 | 10.05 s (9.26 to 11.05) | 8.22 s (7.05 to 9.22) |

Upstream release tag `eda69440e6369c5f8a05c3f69fc809c40dab93a6`, executable SHA-256 `9a0370da82dd156b88421e74bc87deebdb13601a79b67ef3de0b64e2baae876d`, verified against the published release digest. The first Java run was `vanilla-20261207-142413-905`, followed by four runs from `vanilla-20261207-152528-753` through `vanilla-20261207-152639-378` with the same artifacts. The first Rust pair is `moddedmc-20261207-142406-689` (upstream) and `moddedmc-20261207-142410-641` (ours). The upstream internal timer reported 21, 22, 23, 25 and 32 ms on fresh boots (median 23 ms). Our internal timer reported 28, 61, 63, 87 and 92 ms (median 63 ms). Both passed a separate first-login scenario with a server-side player-position query. [Upstream release](https://github.com/Pumpkin-MC/Pumpkin/releases/tag/0.2.2%2B26.3-26.60)

A separate five-pair run compared the same fork compiled as standalone Pumpkin with the moddedMC executable and no archives. Both used the local `pack` profile and engine `317000a59280`. Fresh medians were 48.40 ms standalone and 79.48 ms embedded. Restart medians were 99.51 ms and 107.08 ms. The observed fresh ranges overlapped (37.23 to 109.30 ms and 46.63 to 115.15 ms). Standalone SHA-256 `3ed3f1def27dd3498d5f4b35b47a2cabeb9b99f9f455f70c274af328cf68b2e5`. Raw runs from `pumpkin-20261207-145158-159` through `moddedmc-20261207-145230-038`.

## First resource-pack download

At `612ab307b5`, the server (SHA-256 `d9d214bf6890582022831bb46bf1cf13646796fa402a2262724cd24aa0a9b29c`) loaded 32 archives. The ZIP contained 98,995 entries. Display item definitions accounted for 21.62 MB across 74,627 entries including their ZIP headers and names. Compressed audio payloads accounted for 17.68 MB. The same endpoint delivered 56,166,772 HTTP body bytes with identity encoding and 28,696,395 with gzip. Both gzip requests started together on a fresh server. Their compressed SHA-256 was `0d76b7970b47b2fcad25866dbcece1d06fc8a60213c3c81078019c2cd518473b`. The decoded SHA-1 matched the original ZIP in every case, including a later cached GET. A client explicitly declining gzip also received the original ZIP. The ordinary bot joined and the server reported its position. Raw run `moddedmc-20261207-155749-900`. These byte counts exclude HTTP headers and the Minecraft connection.

The official 26.3 client and shipped companion used the regular download path on `848e0061f4`. Server SHA-256 `307cfe7494461420ed032ae18d17329b87fe05990fdb41952c7600e4ad91842e`, companion JAR SHA-256 `9532fe759f4526f3c6b2ff9f01fb7dab146a90f8503944f4df1b64f9ae21eee6`. The client logged 28,696,395 wire bytes on its first ZIP request and verified the original pack SHA-1. After a graceful server restart Minecraft logged a verified cache hit before opening an HTTP connection, yielding zero resource body bytes. The graphical join and reconnect commands took 19.05 and 15.79 s on loopback. These timings include client work. The client loaded the pack both times. The first attempt checked the limestone display on a frozen server immediately after reconnect and saw zero. Allowing 40 server ticks restored the expected model ID. All 30 steps then passed. The screenshot shows a plain tan cube. This exact pack used the Create release JAR and has known missing model references. Report `run/gzip-rejoin/03022a5ed8c44e4b307a33a0a5e3fbbe/run-000001a250a3862b-8e7caa5d7356449c8fb2d14fdba748d9/report.json`.

## Post-join production traffic

The 32-archive server at `6bd4c4e9766e` (SHA-256 above) and bot `59f364d3eb823cc28825fb644e7876ddfbbca7624673ba1e3c267bfb4ab941bb` used seed 20261126 with view and simulation distances of 10. After the initial chunk stream, the stationary flags-255 bot received 850,067 bytes over 60.64 seconds (841,101 bytes/minute). Complete one-second buckets reached 16,973 bytes/s at p95 and 18,042 bytes/s at peak. The mob-presentation channel accounted for 676,291 bytes in 3,400 packets. Raw run `moddedmc-20261207-142554-508`.

The flags-127 explorer downloaded 56,166,772 resource-pack bytes at join. After the warmup it received 62,823,469 play bytes over 600.04 seconds (6.28 MB/minute), with one-second p95 of 198,911 bytes and peak of 313,310 bytes. It ended at x=9724.91. The 8,073 chunk packets used 44,297,553 bytes. Logical shapes used 11,576,806 bytes and mob presentation used 2,110,832 bytes. The production process measured 446,095,360 bytes idle, 849,766,400 steady and 906,371,072 peak. It sustained 20.00 TPS. In 21 of the 119 complete timing windows p99 reached 50 ms. Raw run `moddedmc-20261207-142915-252`.

On the same route, flags 255 enabled run encoding for shape snapshots. The explorer ended at x=9661.16, receiving 59,305,618 bytes (5.93 MB/minute) including 43,735,356 bytes in 7,981 chunk frames. Logical shapes used 8,843,767 bytes, 23.6% fewer than flags 127. Total observed traffic fell 5.6%, with p95 187,556 bytes/s and peak 216,723 bytes/s. The two routes differed by 92 chunk frames. Windows trimmed the working set during the flags-255 run. Its final-minute medians were 393,455,616 bytes resident and 835,510,272 private, and peak RSS was 903,864,320. Flags 127 had 844,120,064 private bytes. Both averaged 20 TPS, with 59 of 119 flags-255 windows reaching 50 ms p99. Repeat under comparable memory pressure before attributing timing or RSS changes to the encoding. Raw run `moddedmc-20261207-144017-659`.

The single Create factory fixture on the same binary and 32 archives passed the iron-ingot output check, then ran for 60 seconds at 19.99 TPS with all eleven complete timing windows below 50 ms p99 (maximum 46.137 ms). One viewer received 3.81 MB/minute, p95 69,498 bytes/s and peak 93,251 bytes/s. Entity metadata accounted for 2,557,600 bytes in 84,026 packets and relative entity movement accounted for 971,312 bytes in 81,130 packets. Raw run `moddedmc-20261207-145337-693`.

The single factory on `eb835bd161` passed all setup and output assertions before its 60 s measurement at 19.99 TPS. The maximum complete-window p99 was 23.96 ms, with 3.81 MB/min sent. Across eleven 100-tick windows the largest native callbacks averaged 5.19 ms/tick for Create, 1.44 for Sophisticated Backpacks and 0.78 for Epic Knights. Raw run `moddedmc-20261207-152236-718`.

The ten-factory build on `6bd4c4e9766e` failed 126 setup checks including belt formation and iron-ingot output. The incomplete build advanced 561 ticks in 60.01 s (9.35 TPS). Complete-window p99 ranged from 141.10 to 357.19 ms. This run is diagnostic only. PID 53716, scenario SHA-256 `86a9e7d9f23d97542750255b068368a10c1e99215a9f16231c734897196f2a01`, raw run `moddedmc-20261207-145738-418`.

## Matched storage fixture

`perf-world-edits.txt` created a fresh vanilla world seeded with `20261126`, force-loaded a 128Ã—128-block area, placed a polished-andesite platform and stocked a barrel with 17 diamonds, and summoned a tagged armor stand. The same world was copied and converted with the pinned Rust binary's existing `--convert-world` command. Both versions retain 1,685 terrain records, 11 entity records and one POI record.

| Format | World bytes |
| --- | ---: |
| Original stock Java 26.3 Anvil | 7,847,513 |
| Existing Pump conversion | 1,857,113 (23.7% of Anvil) |

The existing converter rewrote 448,422 logical bytes of heightmap tags to 273,692. It exported `Name` and `Properties` block-state entries. Java 26.3 expects a registry string or a compound using `id` and `properties`. The stock server opened the round-tripped world and found the armor stand, but read the barrel at `4103 300 4103` as air and rejected its block entity.

The new [world converter](../../engine/world-converter) imported the same fixture to 2,444,374 bytes (31.1% of Anvil) and exported a 7,851,606-byte Anvil world. An independent Java check found zero decoded-payload SHA-256 differences across 1,697 terrain, entity and POI records. Stock Java 26.3 opened the export and a single command confirmed the barrel's facing, slot 4 with 17 diamonds, and the tagged armor stand. Converter executable SHA-256 `31789c962732062a7f3c848518d0ccbd7631813365d6992ba8c06a5387e6e261`.

Compression probes on the 1,696 decoded terrain and entity records used the lossless export as input. Concatenating records by region before Zstandard level 12 used 1,135,613 bytes before indexing. A single level-19 stream with a 64 MiB window used 959,028 bytes. Grouping NBT fields into shared streams at level 19 used 880,848 bytes before indexing, with packed block-state arrays accounting for 649,976 bytes. The target for the entire original world is 784,751 bytes.

An XZ level-6 stream of the same records used 890,764 bytes before the index and 15,958 bytes of other files. Splitting column lengths from packed block states used 915,353 bytes with the other files and before indexing. These results leave the 10% target open.

Reordering palette indices or encoding changes along individual axes did not reach the size target. The smallest probe stored changes along Z and reached 930,533 bytes including other world files, before indexing.

## Wave 5 measurements (Intel Core i9-13900HX, 32 logical CPUs)

### Lossless Pump v2 storage

Pump v2 (`PUMP\0\0\0\2`) combines a 106-context adaptive range coder for block states and light nibbles, 2D and cross-`WORLD_SURFACE` zigzag heightmap deltas, per-path columnar NBT streams, and best-of `{zstd, raw-deflate}` compression. On the matched `perf-world-edits` fixture (1,685 terrain chunks, 11 entity regions, 1 POI region), Pump v2 compressed the full world from 7,847,513 bytes (Anvil) to **757,170 bytes (9.65% of Anvil)**. Exporting back to Anvil produced 1,697/1,697 identical decoded record SHA-256 hashes, and stock Java 26.3 reloaded the exported world with zero warnings and verified the barrel and armor stand (`[Server] perf-world-verified`).

### Post-join network and RAM (32 BUJA archives, companion flags 4095)

Measured on `pack-dev` SHA-256 `b79de1531282fce4509cab46c4aa920ced232d413721c1c23aaa2e102c915dc5` and `moddedmc-bot` SHA-256 `bec6aa1f3f26502b999d6059a7939b35d9adf50c80c8bc4ab7ed23e92c53206a` with seed `20261126`, view and simulation distance 10, and companion capability flags `4095` (rebased onto `main` as `8191` after `DISPLAY_VISIBILITY_TAGS = 256` landed; streaming Play DEFLATE, compact chunks v4 with intra-chunk BFS light prediction and biome dedup, mob presentation v2, client-side spin overlays, constant-velocity entity motion prediction, stationary keepalive/resting-motion elision, 3D particle/level-event radius culling, and full-cube logical-shape filtering):

| Case (32 BUJA mods) | Play bytes/min | 1s p95 / peak B/s | Steady RSS / Private | Peak RSS | TPS / max p99 | Raw run |
| --- | ---: | ---: | ---: | ---: | ---: | --- |
| `perf-settled` | 75,767 (9.01% of 841 KB/min) | 1,870 / 2,705 | 553.9 / 498.5 MB | 561.0 MB | 20.007 / 27.19 ms (0 >= 50 ms) | `moddedmc-20261208-065057-316` |
| `p1-create-factory-304` | 356,376 (9.35% of 3.81 MB/min) | 6,732 / 6,813 | 574.4 / 519.0 MB | 574.5 MB | 19.995 / 18.01 ms (0 >= 50 ms) | `moddedmc-20261208-065309-507` |
| `perf-explore` (10 min, VD 10) | 2,426,407 (-61.4% vs 127, -45.3% vs Java) | 74,822 / 83,931 | 671.3 / 611.3 MB (357.4 / 326.0 MB idle) | 683.7 MB | 20.001 / 111.20 ms (24/119 >= 50 ms) | `moddedmc-20261208-065514-161` |

The official 26.3 Fabric client with the updated companion JAR passed all 70/70 steps of `tests/client/create/wide-state-wall.txt` (`59.77 FPS`, `p99 = 17.40 ms`, zero companion or rendering errors across join and post-restart reconnect).

### Capacity and tick optimizations (no mods)

Measured on `pack-dev` SHA-256 `ead886bf7760ab1daa0ff1c228ad9b0a0e17195520d8afbe9ad8ce337f7e4c32` with O(1) incremental `EntityIndex`, scoped `EntitySweepGuard`, precomputed/cached `Explosion` raycasts and Y-layer air fast paths, hopper spatial-index short-circuits, and batched `DynamicLightEngine` with `ChunkLightCache`:

- `fill 4096 299 4096 4223 299 4223 minecraft:bedrock` (16,384 blocks): **1.93 s** (down from 135 s, 70× faster).
- `hoppers=8192`: **2.44–3.20 ms/tick**, p99 **4.12–7.13 ms**, **127.0 MB** RSS / **103.8 MB** private (`moddedmc-20261208-075243-285`).
- `tnt=10000` (10,000 simultaneous primed TNT): **26.89 ms/tick** during fuse countdown, **247.94 ms** max detonation tick (down from 13,003 ms, 52.4× faster), **152.5 MB** RSS / **128.7 MB** private (`moddedmc-20261208-075652-746`).
- `tnt_chain_bench` (22×21×22 = 10,164 TNT solid cube, peak 9,820 primed TNT): **5.81 s total** across 49 ticks (`first explosion 6.13 ms`, `mean 118.3 ms`, `p50 92.5 ms`, `max 564.5 ms`, 0 TNT/entities left).

## 2026-12-15 full sweep: no mods, each mod alone, all 33 mods

Two local sweeps on the same machine compare `main` before and after the first Neon performance PRs: the morning sweep at `6c7abb448` (engine `760183943`) and the evening sweep at `bc9d9b845` (engine `82af09bf3`), which adds #3601, #3602, #3607, #3624 and engine #428 and #432. Engine #435 was not yet in the submodule pointer. Windows 11, Intel Core i7-12700H (20 logical), 16 GB RAM, `pack` profile, seed 20261126, VD/SD 10, one run per scenario, with `scripts/perf-suite.ps1` (each mod alone: the same script with one `.mmc` staged, `perf-boot` and `suite/idle-player` only). Other desktop applications used 3–6 cores in both sweeps, and more in the evening. Treat differences under ~15% and the 5- and 10-explorer rows as noisy. The CI comparison below is the clean reference.

The morning 10-explorer runs were marked failed by the shutdown race that #3601 fixed. Their figures come from the last twelve tick windows and the `measure` line in `scenario.log`: 43.75 ms mean, 100.1 ms median p99, 130.7 ms max, 632 MB and about 339% of a core with no mods; 69.81 ms, 149.2 ms, 740.1 ms, 958 MB and about 478% of a core with all mods. The evening mob-farm run lost 199 of its 200 mobs before measuring, so it is left out. CI passed the same scenario.

### CI Perf Suite (4-vCPU `ubuntu-24.04`): 2026-12-14 `ff957d70a` → 2026-12-15 `bc9d9b845`

[Run 49545091048](https://github.com/devmogged/moddedMC-rust/actions/runs/49545091048). The `full` set fails on CI because Quark does not register on Linux ([#3645](https://github.com/devmogged/moddedMC-rust/issues/3645)), so only the no-mod and Create rows exist.

| scenario | boot fresh s | restart s | peak MB | steady MB | tick mean ms | p99 ms | max ms | CPU %core | wire KiB/min | chunks | warns | errors |
|---|---|---|---|---|---|---|---|---|---|---|---|---|
| none/perf-boot | 0.03 → 0.03 (-8%) | 0.03 → 0.02 (-11%) | 55.43 → 55.10 (-1%) | - | - | - | - | - | - | - | 5 → 5 (+0%) | 0 → 0 |
| none/perf-idle | 0.03 → 0.03 (-12%) | - | 59.27 → 58.70 (-1%) | 58.90 → 58.48 (-1%) | 0.17 → 0.17 (+4%) | 0.20 → 0.22 (+8%) | 0.68 → 0.29 (-57%) | 1.00 → 0.97 (-3%) | - | 0 → 0 | 4 → 4 (+0%) | 0 → 0 |
| none/suite/idle-player | 0.03 → 0.03 (-13%) | - | 145.98 → 140.00 (-4%) | 131.37 → 126.16 (-4%) | 2.92 → 2.63 (-10%) | 4.46 → 4.13 (-7%) | 6.45 → 5.84 (-9%) | 7.42 → 8.83 (+19%) | 520.57 → 1612.89 (+210%) | 625 → 529 (-15%) | 5 → 5 (+0%) | 0 → 0 |
| none/suite/explore-1 | 0.03 → 0.03 (-13%) | - | 174.96 → 169.51 (-3%) | 151.40 → 144.23 (-5%) | 3.71 → 3.03 (-18%) | 11.59 → 7.17 (-38%) | 23.63 → 17.29 (-27%) | 33.34 → 26.10 (-22%) | 4309.44 → 3130.93 (-27%) | 750 → 529 (-29%) | 5 → 5 (+0%) | 0 → 0 |
| none/suite/explore-5 | 0.03 → 0.03 (-15%) | - | 415.64 → 351.51 (-15%) | 371.13 → 337.59 (-9%) | 22.38 → 15.88 (-29%) | 42.46 → 32.66 (-23%) | 54.21 → 48.39 (-11%) | 200.25 → 131.51 (-34%) | 6147.99 → 3394.76 (-45%) | 4184 → 2645 (-37%) | 9 → 9 (+0%) | 0 → 0 |
| none/suite/explore-10 | 0.04 → 0.03 (-25%) | - | 541.20 → 556.33 (+3%) | 474.68 → 441.11 (-7%) | 37.78 → 29.74 (-21%) | 57.35 → 51.94 (-9%) | 77.42 → 61.50 (-21%) | 261.93 → 213.61 (-18%) | 5327.98 → 3333.00 (-37%) | 5713 → 5290 (-7%) | 14 → 14 (+0%) | 0 → 2 |
| none/lag-item-flood | 0.03 → 0.03 (-14%) | - | 184.92 → 169.30 (-8%) | 171.98 → 167.68 (-3%) | 1.29 → 1.55 (+21%) | 7.61 → 3.21 (-58%) | 10.68 → 10.54 (-1%) | 4.82 → 6.33 (+31%) | 161.29 → 1648.86 (+922%) | 625 → 529 (-15%) | 4 → 5 (+25%) | 0 → 0 |
| none/lag-mob-farm | 0.03 → 0.03 (-15%) | - | 162.20 → 150.11 (-7%) | 143.54 → 137.92 (-4%) | 5.04 → 4.65 (-8%) | 7.79 → 7.02 (-10%) | 11.57 → 8.13 (-30%) | 11.98 → 13.00 (+8%) | 533.92 → 1720.37 (+222%) | 625 → 529 (-15%) | 4 → 4 (+0%) | 0 → 0 |
| none/lag-redstone-clocks | 0.03 → 0.03 (-8%) | - | 207.63 → 190.38 (-8%) | 142.41 → 138.94 (-2%) | 2.60 → 2.40 (-8%) | 3.54 → 3.06 (-14%) | 7.43 → 4.56 (-39%) | 7.33 → 8.25 (+13%) | 2096.23 → 3229.70 (+54%) | 625 → 529 (-15%) | 4 → 4 (+0%) | 0 → 0 |
| none/lag-pistons | 0.03 → 0.03 (-17%) | - | 181.85 → 161.82 (-11%) | 138.76 → 137.80 (-1%) | 2.18 → 2.07 (-5%) | 3.64 → 3.05 (-16%) | 4.56 → 4.09 (-10%) | 6.72 → 7.45 (+11%) | 822.55 → 2205.95 (+168%) | 625 → 529 (-15%) | 5 → 5 (+0%) | 0 → 0 |
| none/lag-villagers | 0.03 → 0.03 (-13%) | - | 180.24 → 158.82 (-12%) | 144.75 → 136.89 (-5%) | 3.02 → 2.73 (-9%) | 9.57 → 7.98 (-17%) | 20.48 → 16.18 (-21%) | 7.53 → 7.95 (+6%) | 567.93 → 1967.61 (+246%) | 625 → 529 (-15%) | 4 → 4 (+0%) | 0 → 0 |
| create/perf-boot | 0.61 → 0.51 (-16%) | 0.20 → 0.16 (-18%) | 94.78 → 95.20 (+0%) | - | - | - | - | - | - | - | 25 → 7 (-72%) | 0 → 0 |
| create/suite/idle-player | 0.50 → 0.41 (-18%) | - | 177.93 → 171.03 (-4%) | 162.51 → 158.39 (-3%) | 3.07 → 3.07 (-0%) | 4.51 → 4.55 (+1%) | 7.40 → 6.49 (-12%) | 7.75 → 9.62 (+24%) | 442.87 → 1651.71 (+273%) | 625 → 529 (-15%) | 15 → 6 (-60%) | 0 → 0 |
| full/perf-boot ⚠ | - | - | - | - | - | - | - | - | - | - | - | - |
| full/perf-idle ⚠ | - | - | - | - | - | - | - | - | - | - | - | - |
| full/suite/idle-player ⚠ | - | - | - | - | - | - | - | - | - | - | - | - |
| full/suite/explore-1 ⚠ | - | - | - | - | - | - | - | - | - | - | - | - |
| full/suite/explore-5 ⚠ | - | - | - | - | - | - | - | - | - | - | - | - |
| full/suite/explore-10 ⚠ | - | - | - | - | - | - | - | - | - | - | - | - |

Stationary traffic rose 2–10x because chunks are resent to players who are not moving ([#3644](https://github.com/devmogged/moddedMC-rust/issues/3644)). Over 60 s, one idle player received 246 `level_chunk_with_light` frames (1,117 KiB) at `bc9d9b845`. Exploring traffic fell 27–45%, and ticks and memory improved 5–38%.

### Local sweep, morning → evening

| scenario | boot fresh s | restart s | peak MB | steady MB | tick mean ms | p99 ms | max ms | CPU %core | wire KiB/min | chunks | warns | errors |
|---|---|---|---|---|---|---|---|---|---|---|---|---|
| none/perf-boot | 0.75 → 0.79 (+5%) | 0.06 → 0.04 (-32%) | 34.44 → 33.32 (-3%) | - | - | - | - | - | - | - | 5 → 5 (+0%) | 0 → 0 |
| none/perf-idle | 0.07 → 0.05 (-25%) | - | 37.57 → 37.27 (-1%) | 37.55 → 37.25 (-1%) | 0.20 → 0.18 (-6%) | 0.70 → 0.53 (-25%) | 1.01 → 1.05 (+4%) | 1.80 → 1.12 (-38%) | - | 0 → 0 | 4 → 4 (+0%) | 0 → 0 |
| none/suite/idle-player | 0.07 → 0.07 (-4%) | - | 144.61 → 139.86 (-3%) | 135.42 → 126.34 (-7%) | 2.97 → 2.60 (-13%) | 5.52 → 4.93 (-11%) | 7.19 → 10.92 (+52%) | 7.99 → 7.76 (-3%) | 447.82 → 1468.91 (+228%) | 625 → 529 (-15%) | 5 → 5 (+0%) | 0 → 0 |
| none/suite/explore-1 | 0.06 → 0.08 (+47%) | - | 181.95 → 179.35 (-1%) | 166.08 → 159.02 (-4%) | 3.15 → 2.77 (-12%) | 10.79 → 8.02 (-26%) | 34.69 → 18.54 (-47%) | 30.80 → 33.79 (+10%) | 3505.81 → 3094.07 (-12%) | 750 → 529 (-29%) | 5 → 5 (+0%) | 0 → 0 |
| none/suite/explore-5 | 0.06 → 0.06 (-6%) | - | 437.39 → 383.80 (-12%) | 396.64 → 348.82 (-12%) | 21.90 → 18.92 (-14%) | 57.57 → 49.28 (-14%) | 92.70 → 112.22 (+21%) | 233.04 → 188.61 (-19%) | 5031.86 → 3260.79 (-35%) | 4200 → 2638 (-37%) | 9 → 9 (+0%) | 0 → 0 |
| none/suite/explore-10 | - → 0.08 | - | - → 591.57 | - → 443.75 | - → 33.44 | - → 53.58 | - → 213.55 | - → 262.86 | - → 3043.37 | - → 5286 | - → 15 | - → 0 |
| none/lag-item-flood | 0.18 → 0.20 (+14%) | - | 178.55 → 173.71 (-3%) | 173.48 → 162.97 (-6%) | 1.26 → 1.36 (+8%) | 2.81 → 2.38 (-15%) | 11.69 → 11.86 (+2%) | 6.66 → 8.28 (+24%) | 138.97 → 1632.73 (+1075%) | 625 → 529 (-15%) | 4 → 4 (+0%) | 0 → 0 |
| none/lag-mob-farm ⚠ | 0.10 → - | - | 165.27 → - | 142.60 → - | 5.35 → - | 9.68 → - | 29.85 → - | 11.72 → - | 441.48 → - | 625 → - | 4 → - | 0 → - |
| none/lag-redstone-clocks | 0.20 → 0.18 (-11%) | - | 202.92 → 197.41 (-3%) | 149.66 → 135.57 (-9%) | 2.72 → 2.49 (-8%) | 4.58 → 3.95 (-14%) | 6.16 → 5.49 (-11%) | 8.38 → 11.01 (+31%) | 1963.01 → 3270.85 (+67%) | 625 → 529 (-15%) | 4 → 4 (+0%) | 0 → 0 |
| none/lag-pistons | 0.18 → 0.14 (-23%) | - | 173.73 → 170.05 (-2%) | 139.73 → 135.53 (-3%) | 2.99 → 3.86 (+29%) | 4.56 → 7.61 (+67%) | 5.70 → 73.65 (+1193%) | 9.66 → 9.63 (-0%) | 820.89 → 2050.36 (+150%) | 625 → 529 (-15%) | 4 → 3 (-25%) | 0 → 0 |
| none/lag-villagers | 0.13 → 0.16 (+20%) | - | 169.48 → 161.45 (-5%) | 142.14 → 135.15 (-5%) | 3.91 → 4.58 (+17%) | 9.57 → 13.79 (+44%) | 37.76 → 35.21 (-7%) | 10.39 → 13.88 (+34%) | 571.91 → 1925.07 (+237%) | 625 → 529 (-15%) | 4 → 3 (-25%) | 0 → 0 |
| create/perf-boot | 4.53 → 5.34 (+18%) | 0.26 → 0.30 (+16%) | 108.10 → 107.78 (-0%) | - | - | - | - | - | - | - | 25 → 7 (-72%) | 0 → 0 |
| create/suite/idle-player | 3.20 → 4.02 (+26%) | - | 178.23 → 174.17 (-2%) | 162.59 → 159.34 (-2%) | 3.74 → 5.04 (+35%) | 6.45 → 8.71 (+35%) | 7.77 → 26.88 (+246%) | 8.93 → 15.75 (+76%) | 385.48 → 1452.95 (+277%) | 625 → 529 (-15%) | 15 → 5 (-67%) | 0 → 0 |
| full/perf-boot | 45.35 → 56.88 (+25%) | 14.31 → 2.42 (-83%) | 462.63 → 463.68 (+0%) | - | - | - | - | - | - | - | 179 → 11 (-94%) | 0 → 0 |
| full/perf-idle | 47.04 → 43.33 (-8%) | - | 465.55 → 464.59 (-0%) | 221.85 → 227.84 (+3%) | 0.57 → 0.47 (-17%) | 1.14 → 1.08 (-5%) | 1.88 → 3.12 (+66%) | 1.72 → 1.87 (+9%) | - | 0 → 0 | 91 → 7 (-92%) | 0 → 0 |
| full/suite/idle-player | 48.80 → 42.35 (-13%) | - | 463.45 → 465.16 (+0%) | 317.76 → 319.77 (+1%) | 16.79 → 18.69 (+11%) | 29.27 → 31.44 (+7%) | 34.78 → 385.50 (+1008%) | 34.57 → 33.55 (-3%) | 1656.52 → 1738.48 (+5%) | 625 → 529 (-15%) | 92 → 8 (-91%) | 1 → 0 (-100%) |
| full/suite/explore-1 | 79.03 → 89.28 (+13%) | - | 458.78 → 465.85 (+2%) | 364.91 → 359.56 (-1%) | 12.39 → 12.23 (-1%) | 49.26 → 44.95 (-9%) | 82.84 → 73.42 (-11%) | 75.14 → 77.11 (+3%) | 5046.30 → 3358.95 (-33%) | 750 → 529 (-29%) | 92 → 8 (-91%) | 7 → 0 (-100%) |
| full/suite/explore-5 | 54.44 → 77.62 (+43%) | - | 716.95 → 598.65 (-16%) | 663.43 → 553.95 (-17%) | 41.28 → 48.91 (+18%) | 120.13 → 128.01 (+7%) | 205.89 → 382.88 (+86%) | 371.75 → 308.96 (-17%) | 8648.43 → 3501.97 (-60%) | 4204 → 2625 (-38%) | 97 → 14 (-86%) | 25 → 0 (-100%) |
| full/suite/explore-10 | - → 58.40 | - | - → 794.16 | - → 674.53 | - → 107.18 | - → 284.77 | - → 391.95 | - → 301.21 | - → 2307.38 | - → 5002 | - → 21 | - → 2 |

### Each mod alone, morning → evening (no-mod idle player: 2.97 → 2.60 ms)

The six Create add-ons need Create and appear only in the all-mods sweep. alexs-mobs slowed from 11.25 to 27.95 ms ([#3646](https://github.com/devmogged/moddedMC-rust/issues/3646)).

| mod | boot fresh s | restart s | idle tick ms | RSS MB | wire KiB/min |
|---|---|---|---|---|---|
| alexs-mobs | 0.99 → 1.23 (+24%) | 0.12 → 0.21 (+72%) | 11.25 → 27.95 (+148%) | 146.53 → 142.92 (-2%) | 724.29 → 1953.63 (+170%) |
| alexscaves | 3.07 → 2.69 (-12%) | 0.95 → 0.84 (-11%) | 5.28 → 9.82 (+86%) | 162.12 → 152.33 (-6%) | 429.48 → 1146.09 (+167%) |
| create-copper-zinc | 0.17 → 0.56 (+220%) | 0.07 → 0.18 (+147%) | 5.04 → 5.04 (-0%) | 134.95 → 127.66 (-5%) | 512.13 → 1346.25 (+163%) |
| curios | 0.27 → 0.25 (-10%) | 0.08 → 0.08 (-2%) | 4.50 → 2.91 (-35%) | 136.32 → 131.81 (-3%) | 571.55 → 1505.23 (+163%) |
| easy-villagers | 0.21 → 0.16 (-27%) | 0.09 → 0.06 (-35%) | 4.41 → 2.33 (-47%) | 134.19 → 129.71 (-3%) | 477.40 → 1602.78 (+236%) |
| corpse | 0.26 → 0.43 (+68%) | 0.07 → 0.08 (+15%) | 4.34 → 3.68 (-15%) | 131.25 → 126.20 (-4%) | 541.68 → 1591.75 (+194%) |
| create-ultimate-factory | 0.23 → 0.11 (-52%) | 0.12 → 0.04 (-66%) | 4.23 → 3.24 (-23%) | 135.38 → 127.39 (-6%) | 429.92 → 1654.73 (+285%) |
| create | 5.49 → 4.33 (-21%) | 0.34 → 0.21 (-38%) | 4.22 → 4.84 (+15%) | 167.48 → 155.21 (-7%) | 455.82 → 1490.68 (+227%) |
| create-recycle | 0.45 → 0.25 (-43%) | 0.09 → 0.05 (-45%) | 4.11 → 2.31 (-44%) | 133.59 → 131.80 (-1%) | 402.79 → 1631.50 (+305%) |
| recruits | 0.22 → 0.26 (+18%) | 0.07 → 0.09 (+43%) | 4.04 → 4.66 (+15%) | 136.67 → 131.97 (-3%) | 466.82 → 1434.88 (+207%) |
| epic-knights | 0.26 → 0.17 (-35%) | 0.11 → 0.06 (-40%) | 3.97 → 2.67 (-33%) | 132.56 → 130.92 (-1%) | 443.01 → 1527.70 (+245%) |
| compasses | 0.24 → 0.55 (+128%) | 0.09 → 0.64 (+599%) | 3.91 → 5.97 (+53%) | 136.53 → 123.91 (-9%) | 495.35 → 1490.09 (+201%) |
| lootr | 0.39 → 0.39 (+1%) | 0.07 → 0.06 (-8%) | 3.80 → 2.81 (-26%) | 136.46 → 132.78 (-3%) | 583.58 → 1841.81 (+216%) |
| refinedstorage | 1.76 → 1.62 (-8%) | 0.10 → 0.11 (+12%) | 3.79 → 3.17 (-17%) | 142.45 → 132.21 (-7%) | 471.31 → 1381.40 (+193%) |
| port-chunky | 0.17 → 0.14 (-14%) | 0.06 → 0.05 (-13%) | 3.67 → 2.96 (-19%) | 132.13 → 126.27 (-4%) | 434.91 → 1546.29 (+256%) |
| siege-weapons | 0.22 → 0.24 (+9%) | 0.07 → 0.08 (+18%) | 3.62 → 2.94 (-19%) | 135.21 → 127.92 (-5%) | 552.57 → 1567.69 (+184%) |
| polymorph | 0.14 → 0.09 (-34%) | 0.06 → 0.04 (-31%) | 3.59 → 2.79 (-22%) | 129.99 → 127.20 (-2%) | 493.98 → 1690.02 (+242%) |
| legendary-monsters | 0.56 → 0.45 (-18%) | 0.10 → 0.07 (-23%) | 3.50 → 2.46 (-30%) | 139.21 → 136.27 (-2%) | 409.26 → 1421.51 (+247%) |
| musketmod | 0.30 → 0.20 (-33%) | 0.08 → 0.05 (-39%) | 3.41 → 2.28 (-33%) | 137.06 → 129.72 (-5%) | 442.99 → 1583.58 (+257%) |
| saints-dragons | 0.73 → 0.53 (-27%) | 0.10 → 0.08 (-17%) | 3.38 → 3.60 (+6%) | 137.72 → 137.85 (+0%) | 402.80 → 1957.24 (+386%) |
| farmersdelight | 2.41 → 1.68 (-30%) | 0.14 → 0.10 (-24%) | 3.36 → 2.80 (-17%) | 141.50 → 134.95 (-5%) | 518.15 → 1353.02 (+161%) |
| sophisticated-storage | 1.26 → 1.30 (+3%) | 0.36 → 0.13 (-65%) | 3.35 → 2.47 (-26%) | 138.66 → 128.73 (-7%) | 332.44 → 1319.42 (+297%) |
| small-ships | 0.32 → 0.72 (+122%) | 0.06 → 0.09 (+33%) | 3.33 → 4.16 (+25%) | 135.57 → 127.47 (-6%) | 531.51 → 1595.49 (+200%) |
| sophisticated-backpacks | 0.32 → 0.43 (+34%) | 0.07 → 0.08 (+14%) | 3.29 → 4.22 (+28%) | 133.24 → 127.08 (-5%) | 437.82 → 1966.12 (+349%) |
| storagenetwork | 0.80 → 0.61 (-24%) | 0.08 → 0.07 (-18%) | 3.19 → 2.42 (-24%) | 135.68 → 132.87 (-2%) | 505.48 → 1605.36 (+218%) |
| quark | 8.04 → 5.62 (-30%) | 4.22 → 0.86 (-80%) | 3.17 → 3.09 (-3%) | 188.35 → 184.59 (-2%) | 1071.03 → 1287.40 (+20%) |
| wayshrine | 0.12 → 0.12 (+4%) | 0.06 → 0.05 (-12%) | 3.03 → 2.61 (-14%) | 133.43 → 126.02 (-6%) | 540.42 → 1641.72 (+204%) |

### Create machine benches (Create only, morning)

| Bench | TPS | Tick mean / p99 / max (ms) | CPU (% of a core) | RSS (MB) | Wire (KiB/min) |
|---|---|---|---|---|---|
| p1-create-factory-304 | 20.0 | 3.16 / 8.93 / 17.0 | 9.2 | 210 | 3,351 |
| p1-create-shafts | 20.06 | 4.65 / 8.66 / 8.7 | 14.8 | 186 | — |
| p1-create-train-10 | 20.0 | 2.55 / 4.10 / 4.5 | 10.2 | 216 | 858 |
| p1-create-windmill-1000 | 20.0 | 3.32 / 5.54 / 14.4 | 11.7 | 186 | 12,113 |

## Fixed-radius pregeneration receipt (Refs #2513)

The [historical W5 record](https://github.com/devmogged/moddedMC-rust/blob/83c66c6ca4ba18024e92a07151b6e8d1dc39bdb1/docs/BACKLOG.md#L43)
reports a laptop with 16 cores/32 threads, seed 12345, native compiled-in
`pack` versus Fabric 26.3 + Chunky 1.5.66 with `-Xmx4G`. At radius 1000
(16,129 chunks) it recorded 29.7 s / 589 MB peak versus 105.6 s / 2,263 MB,
and at radius 500 (4,225 chunks) 7.4 s / 495 MB versus 32.8 s / 2,674 MB.
A [later F6 record](https://github.com/devmogged/moddedMC-rust/blob/0abcf6816dfb4f01aefe1cecfb25b935e0b6e30d/docs/BACKLOG.md#L18)
compares native compiled-in and drop-in forms only on Windows: three-run medians at
radius 1000 were 28.55 s / 602 MiB and 26.30 s / 587 MiB (about 565 and
613 selected chunks/s). The modern single-mod idle suite is not a pregen
measurement. None of these historical summaries binds actual CPU time,
current artifact hashes and retained same-selection stopped-save coverage.
The existing feature-generation parity limitation remains. Do not turn
these values into a new current #2513 baseline or a 3,000 chunks/s claim.

`scripts/pregen-bench.ps1` and its Node driver are unchanged. That old
driver times a completion message, samples peak memory, can acquire
missing reference inputs and removes successful working directories.
It does not produce a complete, independently checked #2513 receipt.
Do not run it merely to validate this new opt-in format.

When a matched benchmark is separately authorized, retain the exact local
native server and `port-chunky` package, Java 26.3 server, matching original
Chunky package, Fabric launcher and Java executable, without fetching
missing files. Benchmark the same machine and permitted logical CPU set
with one process at a time, record actual per-side generation worker caps,
native app and engine revisions and `pack` build, Java/Fabric version and
heap, seed-query and actual selection receipts, fresh worlds with no saved
selected chunks before starting (use a center away from already prepared
spawn terrain), completion count and independently measured wall time for
generation and subsequent flush/clean stop separately. Keep process CPU
time and peak RSS sampled over the **same generation window**, not process
lifetime or machine-wide CPU. Record independently inspected complete
selected Full chunk coverage after the clean stop, and retain both stopped
saves and their manifests. Repeat paired measurements under the same
conditions and compare the actual saved terrain, features/structures and
biomes using the pinned engine worldgen guide and [harness](../HARNESS.md).
A light or block/biome sample alone is not whole-world byte identity.

The optional offline checker processes a caller-authored JSON receipt in
one trusted private directory containing explicitly selected artifacts and
retained evidence. Use lowercase SHA-256 values recorded independently
when the bytes were measured; a manifest is not a build attestation.
The schema is:

- Top level: `schema: 1`, `machine`, `selection`, `native` and `java`.
- `machine`: `cpu`, `os`, `architecture`, `conditions` (printable descriptions),
  `logical_cpus`, `physical_cores`, `ram_bytes`, `cpu_ids` (sorted distinct logical IDs).
- `selection`: signed 64-bit `seed`, `dimension: "minecraft:overworld"`,
  `shape: "square"`, integer block `center: [x,z]`, one integer block
  `radius` (1–10,000), `pattern: "ring"`, `rate_limit: 0`. This deliberately
  limits the fixed-radius format to the square/ring case; the native
  Selection rounds radius upward to 16-block chunks, giving
  `(2 * ceil(radius / 16) + 1)^2` selected chunks.
- Both sides: `game_version: "26.3"`, exact three-component `chunky_version`
  (equal in both), separately observed `observed_selection` with all the
  selection fields, actual `cpu_ids`, `worker_cap`, `fresh_world: true`,
  `resumed: false`, `selected_saved_before: 0`, actual `completed` and
  `selected_full_after` counts, `clean_stop: true`, `generation_ms`,
  `flush_ms`, `generation_cpu_ms`, `generation_peak_rss_bytes`, `files`.
  The latter two measurements can be null only to describe an incomplete
  receipt; no CPU or RSS is inferred. CPU percentage is derived as
  process CPU milliseconds divided by generation wall milliseconds,
  multiplied by 100 (one logical CPU = 100%).
- Native additionally: full `app_commit`, full `engine_commit`, `profile: "pack"`.
  Java additionally: `java_version`, `fabric_version`, `heap_max_bytes`.
- Each entry in `files` is exactly
  `{"path": "native/server", "bytes": 123, "sha256": "<64 lowercase hex>"}`
  with the actual file's size and digest; the path is relative to the
  receipt directory. Both sides have `server`, `chunky`, `settings`
  (record of the actual configuration/arguments), `console` (raw seed,
  selection, completion, flush and stop), `monitor` (timed samples),
  `coverage` (actual selected before/after count report), and
  `saved_manifest` (retained stopped-save hash inventory). Java additionally
  has `fabric_launcher` and `java_runtime`. No symlink/reparse redirects,
  duplicate path or physical-file roles, missing files or fallback paths
  are accepted. This is a trusted directory check, not an isolation
  sandbox against concurrent writers or external hardlink aliases.

```sh
python scripts/pregen_receipt.py /approved/local/pair/receipt.json
```

The checker verifies exact metadata shape, paired selection/counts,
CPU-set consistency and the size/SHA-256 of those selected existing
files. Exit 0 reports **metadata and hashes match**; exit 2 is incomplete
or refused. It preserves the input in the output and reports the derived
chunks/s and one-logical-CPU percentage, without writing files, parsing
arbitrary report semantics, inspecting the saved world or launching any
benchmark. Logs, coverage, manifest contents, actual runtime identity,
and measurement accuracy remain for independent review. This is a
receipt integrity prerequisite, not qualification of either server or
completion of #2513. The new checker has synthetic controls only.
