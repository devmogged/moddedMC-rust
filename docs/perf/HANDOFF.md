# Performance handoff, 7 December 2026

Resume in `N:\git repos\moddedMC-rust\.wt\sol-perf` on `sol/perf-candidate`. The engine checkout in that worktree is on `sol/perf-engine`. The archival pack branch heads are `sol/perf-baseline@f304a9394c` and `sol/perf-harness@c1a18d86ce`. The archived engine head is `sol/logical-mob-spawn-caps@7298751c3`. The candidate code, tracked client fixture, factory WIP and measurements end at `1828c1809e`, followed by this handoff. The last measured engine is `317000a5928067d690b1e6262cf8dc91b01f7a37`. The performance branches are pushed and unmerged. The original comparison point was pack `e86c4c71df4a662bcc0e4d115b03075a4f76456a` and engine `0cffda3cdb54c1c1bdd241cad2fe538a3b55d5b2`. At handoff the public tips were `fd82e36692` and `ad988d123`. Keep the original sample identifiable and run a fresh main comparison before making a current-main speedup claim.

## Measurements on the i9-13900HX

Decimal MB throughout. The gameplay preset was the default. All successful modded measurements below used 32 archives. The full staged set contains 33. No performance-preset comparison has been run. [Run settings, SHA-256 values and raw run IDs](BASELINE.md)

| Target | Starting measurement | Latest measured candidate | Reference or remaining proof |
| --- | --- | --- | --- |
| Process launch to ready, 20 ms bare, 30 ms BUJA | 173.54 s fresh with 32 archives and allocation diagnostics | Three production BUJA pairs at the registry checkpoint had medians of 25.32 s fresh and 9.63 s restart. Five bare-candidate pairs gave 97.43 and 94.69 ms. | Upstream Pumpkin 57.89 and 104.68 ms process-to-ready. Upstream's own fresh internal timer had a 23 ms median. Java 10.05 and 8.22 s. |
| 200–400 MB after 10 min exploring at VD 10 | Partial 28/33 load, timed out, 1,602.71 MB peak | Flags 127 completed at 446.10 MB idle, 849.77 MB steady and 906.37 MB peak. New registry ownership reduced median **boot-pair peak** from 900.88 to 634.88 MB. | Java idle 732.26 MB, steady 1,690.14 MB, peak 1,696.56 MB. Repeat exploration on the latest artifact. The 393.46 MB flags-255 resident sample had 835.51 MB private bytes under OS trimming. |
| Steady traffic, 5–10% of starting bytes/player/min | Original archive set could not finish. First completed asset-only explorer 5.08 MB/min. | Flags 255 gave 0.84 MB/min settled, 5.93 exploring, 3.81 in a single working Create factory. Explorer p95/peak 187,556/216,723 bytes/s. | Java exploration 4.44 MB/min. Flags 127 explorer was 6.28 MB/min. Shape bytes fell 23.6% with run encoding, total fell 5.6%. Chunk counts differed by 92. |
| First pack download and verified reconnect | 56,166,772 resource ZIP body bytes | 28,696,395 bytes, down 48.9%. Reconnect after restart required zero pack body bytes. The official client completed both loads and all 30 checks. | First graphical join 19.05 s, reconnect 15.79 s on loopback. The earlier 426 ms join used a bot. Neither timing is an internet benchmark. |
| 100× capacity at 20 TPS and p99 below 50 ms | Initial exploration and ten-factory fixture failed at different stages | One 304-block factory sustained 19.99 TPS with worst complete-window p99 of 23.96 ms on the profiled candidate. The incomplete ten-factory workload ran at 9.35 TPS. | No matched capacity boundary. Java exploration averaged 20 TPS, with 10 of 119 p99 windows reaching 50 ms. Production Rust flags 127 had 21 of 119. Java Create requires its matching loader/client. |
| World ≤10% of identical Anvil with two-way conversion | Old converter 1,857,113 bytes (23.7%), lost barrel on Java reload | Lossless import 2,444,374 bytes (31.1%), re-export 7,851,606 bytes. 1,697 terrain/entity/POI records had identical decoded-payload SHA-256. Official Java opened the export with edits intact. | Original Anvil 7,847,513 bytes. Target ≤784,751 bytes. Grouped NBT streams reached 880,848 bytes before indexing. Export of arbitrary native mod registry states remains open. |
| Worldgen 5× Java | Four-chunk Java readiness probe passed | No qualifying sweep or speedup | Measure exact new chunks per second and generator determinism. |
| Render radius 2,048 chunks | Pinned chunk offset table stops at 32, stock client setting is a signed byte | No target-radius implementation or visual proof | Verify far terrain separately from simulation distance and the VD-10 comparison. |

## Findings to preserve

- The ZIP contains 98,995 entries, including 74,627 display-item definitions. Those definitions occupy 21.62 MB including member headers and paths. Audio payloads occupy 17.68 MB. Many display IDs have identical bytes, but client rigs, overrides and existing scenarios address the IDs individually. HTTP gzip preserves every ZIP byte. The server builds a disk-backed gzip file on demand, shares it across requests and validates its decoded bytes before reuse on restart. The slot test used server SHA-256 `307cfe7494461420ed032ae18d17329b87fe05990fdb41952c7600e4ad91842e`, companion `9532fe759f4526f3c6b2ff9f01fb7dab146a90f8503944f4df1b64f9ae21eee6` and offered SHA-1 `3b9c54919c986448bf4ec81b13116ad4b761d94e`.
- The first reconnect check saw zero limestone displays while the world was frozen. The same model was present before disconnect. After 40 server ticks the rerun found one expected display and passed. First-join break and replacement produced counts of one, zero and one. This fixture supplied the Create release JAR. Its screenshot shows a plain tan cube. Use the authorized Alex’s Caves release assets for the artwork comparison. The grouped download and model-reference assertions are reproducible with the tracked client fixture. [Client report](../../run/gzip-rejoin/03022a5ed8c44e4b307a33a0a5e3fbbe/run-000001a250a3862b-8e7caa5d7356449c8fb2d14fdba748d9/report.json)
- The original ten-factory setup failed 126 checks. Belts formed in counts of eight, eight, five, then zero in the last seven rigs. A 250 ms wall-time wait is too short for a five-server-tick connector cooldown at low TPS. A six-tick sprint after verifying the first-shaft selection formed the belt at 6 TPS. Three rigs then formed 24 belts and produced ingots in each. One eight-second initial motor readiness assertion failed. Commit `1733ea06ae` raises it to 45 seconds and retains the belt and output assertions. The revised three- and ten-rig runs are pending. Do not use failed setups to compute capacity.
- Waystones initially failed on `moddedmc:player_pair_slots` version 1. The paired-player-slot host transaction now exists on the candidate. The next isolated load showed the staged archive requires a larger `moddedmc:dimension_travel` table. The public host exposes V5. Inspect the corresponding private follower implementation at `private/sol/wcc-waystones-private`, particularly `e5eec1caf4`, and integrate the compatible generic host and engine behavior. A successful registration alone is insufficient to verify follower transfer. Preserve the exact 32-archive set for comparisons and separately run all 33 with explicit load assertions.
- The largest known costs after join are chunk/light frames (43.74 MB on the flags-255 route), mob presentation when settled (676,291 bytes in 3,400 frames per sample), and factory metadata and relative movement (2.56 MB and 0.97 MB). The single-factory native callbacks averaged 5.19 ms/tick in Create, 1.44 in Sophisticated Backpacks and 0.78 in Epic Knights. The current client refreshes mob presentation leases every 20 server ticks and expires them after 60 client ticks. Preserve retracking, UUID checks, pose age and lease behavior.

## Resume commands

1. Inspect both worktrees and disk, then set the local environment in PowerShell. The build gate checks **75 GiB free on N: and 30 GiB free on C:** in the installed wrapper. The owner reserved N: for builds, downloads and scratch. Keep using the existing target. A bare `-p` after the wrapper name can bind to a PowerShell common parameter and silently drop the crate selection. Pass the full argument array via `-Rest`.

    ```powershell
    Set-Location 'N:\git repos\moddedMC-rust\.wt\sol-perf'
    git status -sb
    git -C engine/pumpkin status -sb
    Get-PSDrive N
    $gate = (Resolve-Path '..\build.ps1').Path
    $env:TEMP = (Resolve-Path cache/perf/temp).Path
    $env:TMP = $env:TEMP
    $env:CARGO_HOME = (Resolve-Path cache/perf/cargo-home).Path
    $env:GRADLE_USER_HOME = (Resolve-Path cache/perf/gradle).Path
    $env:JAVA_HOME = (Resolve-Path '../../cache/jdk-25.0.5+8').Path
    $env:JAVA_TOOL_OPTIONS = '"-Djava.io.tmpdir=' + $env:TEMP + '" -XX:-UsePerfData'
    $env:PUMPKIN_MINECRAFT_SERVER_JAR = (Resolve-Path cache/perf/vanilla-26.3/server.jar).Path
    $env:MODDEDMC_ASSET_JARS = (Resolve-Path '../../cache/create-1.21.1-6.0.10.jar').Path
    $env:MMC_CLIENT_WAIT = 'block'
    $env:MMC_BUILD_WAIT = 'block'
    $bin = 'N:\mmc-target\sol-perf\pack'
    $server = Join-Path $bin 'pack-dev.exe'
    $bot = Join-Path $bin 'moddedmc-bot.exe'
    $java = Join-Path $env:JAVA_HOME 'bin/java.exe'
    $mods = (Resolve-Path cache/perf/buja-compatible/mods).Path
    $allMods = (Resolve-Path cache/perf/buja/mods).Path
    $source = '848e0061f4'
    ```

2. The installed executable already matches the SHA above. Record a new source commit and binary SHA after rebuilding. Run the focused checks for the actual branch you plan to land. Current host suite 392 passed, 22 ignored. All-targets host Clippy and the companion suite passed. Earlier bot tests passed 14. A broader Clippy invocation also reached the benchmark bot and failed its test-module placement and channel-counter `if let` lint. The engine spawn-cap regression, differential gate and rebased delivery remain pending.

    ```powershell
    & $gate -Command cargo -Rest @('build','--manifest-path','engine/Cargo.toml','--locked','--profile','pack','-p','pack-dev','-p','moddedmc-bot','-p','moddedmc-harness')
    & $gate -Command cargo -Rest @('test','--manifest-path','engine/Cargo.toml','--locked','--profile','pack','-p','moddedmc-host','--lib')
    & $gate -Command cargo -Rest @('clippy','--manifest-path','engine/Cargo.toml','--locked','--profile','pack','-p','moddedmc-host','--all-targets')
    & '../../cache/gradle-9.9.1/bin/gradle.bat' -p companion --no-daemon test
    Get-FileHash $server,$bot
    ```

3. First rerun `perf-explore` on the **new registry** binary with the 32 known archives and matched flags. Collect working set and private bytes, packet categories, route endpoint, chunk frames and complete p99 windows. Repeat under comparable host load. Rebuild around the actual main tip for the denominator. On the full 33-archive run keep the harness requirement that every archive registers. The earlier pre-registry binary is `cache/perf/artifacts/terrain-carrier/pack-dev-eb835bd161.exe`.

    ```powershell
    & scripts/perf.ps1 -Scenario tests/bench/perf-explore.txt -Port 26750 -Server $server -ServerCommit $source -ModsDirectory $mods -BotExe $bot -Companion
    & scripts/perf.ps1 -Scenario tests/bench/perf-settled.txt -Port 26750 -Server $server -ServerCommit $source -ModsDirectory $mods -BotExe $bot -Companion
    & scripts/perf.ps1 -Scenario tests/bench/perf-boot.txt -Port 26750 -Server $server -ServerCommit $source -ModsDirectory $allMods
    & scripts/perf.ps1 -Scenario tests/bench/perf-boot.txt -Port 26752 -JavaExe $java -VanillaJar $env:PUMPKIN_MINECRAFT_SERVER_JAR
    & "$bin/moddedmc-harness.exe" client tests/client/alexscaves-limestone-overlay.txt --subject $server --subject-mods $mods --port 26757 --startup-timeout-ms 900000 --run-root run/gzip-rejoin --json
    ```

4. Regenerate three factories from the WIP fixture, run them, then regenerate ten. Inspect belt, motor and ingot assertions per copy before accepting the sample. Use the local capacity driver for the vanilla-mechanics matrix. Its explicit executable and commit arguments replace its stale reference to a Windows temp executable. The original e86 baseline executable is absent from the retained N: artifact directory. Use the historical hash in BASELINE.md when reproducing it. The updated local driver passed PowerShell parsing. The whole matrix has not been executed. Run one measured server at a time. Bracket and repeat the largest passing count on each subject. Java 26.3 cannot load Create, which requires a separate matched Java modded reference.

    ```powershell
    $factory = & scripts/new-perf-scenario.ps1 -Workload create-factories -Count 3
    & scripts/perf.ps1 -Scenario $factory -Server $server -ServerCommit $source -ModsDirectory $mods -BotExe $bot -Companion -Port 26750
    $factory = & scripts/new-perf-scenario.ps1 -Workload create-factories -Count 10
    & scripts/perf.ps1 -Scenario $factory -Server $server -ServerCommit $source -ModsDirectory $mods -BotExe $bot -Companion -Port 26750
    & cache/perf/run-capacity-reference.ps1 -Server $server -ServerCommit $source -ModsDirectory $mods -Output cache/perf/capacity-candidate.jsonl
    ```

    The driver covers 30,000 TNT, 10,000 items, 5,000 mobs, 8,192 hoppers, 4,096 redstone units and ten bots. `scripts/new-perf-scenario.ps1` also generates `create-windmills` and `create-trains`. Generate specific counts before comparing them. A generated scenario is a snapshot of its source fixture.

5. Continue lossless storage against the retained unmodified Java world. Confirm all record hashes before starting Java, then check the tagged armor stand, barrel facing and 17 diamonds in slot 4 on the export. The converter needs a new destination each time. Prove generator determinism across processes, generation order, datapacks and generator versions before using pristine markers. Preserve unknown or modified NBT. The lower-priority worldgen and render-distance work still need independent test fixtures.

    ```powershell
    & $gate -Command cargo -Rest @('build','--manifest-path','engine/Cargo.toml','--profile','pack','--locked','-p','moddedmc-world-converter')
    $world = (Resolve-Path 'run/perf/vanilla-20261207-082833-963/world').Path
    $out = Join-Path (Resolve-Path cache/perf).Path ("convert-" + (Get-Date -Format yyyyMMdd-HHmmss))
    New-Item -ItemType Directory -Path $out | Out-Null
    & "$bin/moddedmc-world-converter.exe" pump $world "$out/pump"
    & "$bin/moddedmc-world-converter.exe" anvil "$out/pump" "$out/anvil"
    & $java cache/perf/CompareRegions.java $world "$out/anvil"
    $sweep = & scripts/new-perf-scenario.ps1 -Workload chunks -Count 64
    & scripts/perf.ps1 -Scenario $sweep -Port 26750 -Server $server -ServerCommit $source
    & scripts/perf.ps1 -Scenario $sweep -Port 26752 -JavaExe $java -VanillaJar $env:PUMPKIN_MINECRAFT_SERVER_JAR
    ```

6. Validate on current private-fork `moddedmc` before advancing the public pointer. Keep collaborators’ branches and worktrees intact. The archival engine branch has an upstream-tracking setting of `origin/moddedmc`. Use explicit source and destination refs on any push. Observe the two-hour pointer-bump rule, five-run/hour CI budget and queued human work. No PRs were opened or merged during handoff.

## Disk and evidence

Build, Cargo home, Gradle home, Java temporary files, artifact staging, downloaded JARs and run directories used for this handoff are on N:. Earlier sessions placed some build/incremental caches on C: behind N: junctions. The active pack incremental directory and build children were checked at handoff and had no C: junctions. The historical restoration script moves or deletes C: data and must stay unused under the owner's current instruction. Changing TEMP alone does not relocate existing junctions. Five redundant boot-run archive caches and mod staging copies were deleted after retaining the manifests, summaries, logs, registry files and an identical reference ZIP.

The harness's process-to-ready includes Windows process creation. It times first login separately. Raw `start` time in the graphical runner includes client and launcher work. A fresh directory can have a warm OS page cache. The steady network metric excludes login and initial resource transfer. The bot fetches the ordinary ZIP on each join. The graphical runner clears external pack URL/bind overrides for isolation. Use the client download log and verified cache hit when checking its wire bytes. Working-set trims can make resident memory look smaller while private committed memory stays high. Allocation diagnostics add overhead and exclude allocations made inside native DLLs.

Each benchmark under `run/perf/<subject>-<timestamp>/` retains `inputs.json`, `measurements.jsonl`, `scenario.log` and, when it reaches analysis, `summary.json`. `inputs.json` identifies the binaries and individual archives by SHA-256. Failed runs may lack a summary. See the original world and converter paths below. The `cache/perf/` inventory below uses paths relative to that directory. It is local to this worktree. Keep generated assets, original release JARs and private archives out of Git.


| Local paths under `cache/perf/` | Contents |
| --- | --- |
| `__pycache__/`, `artifacts/`, `buja/`, `buja-compatible/`, `cargo-home/`, `client-carrier-mods/`, `diagnostic-mods/`, `gradle/`, `lossless-probe/`, `manifest-probe/`, `scenarios/`, `stall-entities-anvil/`, `stall-entities-pump/`, `storage-probe/`, `temp/`, `tools/`, `upstream-pumpkin/`, `vanilla-26.3/`, `waystones-only/` | Staged artifacts and fixtures |
| `build-buja.ps1`, `capture-stall.ps1`, `category-fix-engine.patch`, `category-fix-host.patch`, `client-pack-rejoin.txt`, `client-terrain-display.txt`, `client-zip-bytes.py`, `CompareRegions.java`, `compression-ceiling.py`, `connector-timing-ticks.txt`, `connector-timing.txt`, `converter-Cargo.lock`, `converter-lock.patch`, `count-entity-types.py`, `count-modded-entities.py`, `diagnose-rabbits.py`, `diagnose-registration.ps1`, `engine-pack.toml`, `explore-smoke.txt`, `http-util-26.3.txt`, `measure-compression.py`, `measure-nbt-columns.py`, `mod-load-diagnostic.txt`, `perf-manifest-failure.txt`, `probe-palette-columns.py`, `probe-section-order.py`, `probe-shape-runs.py`, `probe-zip-gzip.py`, `probe-zip-gzip.txt`, `read-position.py`, `replay-stall.txt`, `restore-build-cache.ps1`, `run-capacity-reference.ps1`, `terrain-priority-engine.patch`, `terrain-priority-host.patch`, `toxic-caves-carriers.txt`, `verify-lossless-world.txt`, `verify-world-edits.txt`, `waystones-generic-host.patch` | Investigation scripts, cases, patches and saved inputs |
| `boot-registry-transfer.log`, `build-9e5fcfd629.log`, `build-full-resource-cache.log`, `build-gzip-persist.log`, `build-standalone-pumpkin.log`, `clippy-gzip-host-fixed.log`, `clippy-gzip-host.log`, `clippy-transfer.log`, `companion-gzip-test-255.log`, `companion-gzip-test.log`, `connector-timing-ticks.log`, `connector-timing.log`, `factories10-harness.log`, `factories3-verified-cooldowns.log`, `gzip-rejoin-report.json`, `host-suite-usercache-20261207.json`, `http-gzip-result.json`, `profile-factory-single.log`, `test-gzip-sidecar.log` | Logs and result files |

The upstream Windows binary is `cache/perf/upstream-pumpkin/pumpkin-X64-Windows.exe`. The retained lossless native and exported copies are `cache/perf/lossless-probe/pump` and `cache/perf/lossless-probe/anvil`. Use `cache/perf/verify-lossless-world.txt` to check a copy of the export in Java. `cache/perf/client-zip-bytes.py` was an exploratory proxy attempt. The graphical harness clears those overrides, so its proxy count cannot establish reconnect bytes. The tracked client fixture and real client's logs establish them.

## Branch and commit inventory

The branch columns identify rebases and cherry-picks of the same work. Every listed SHA was outside the target branch at this snapshot. `git cherry` found no patch-equivalent target commits. Individual commits with no isolated A/B timing have no attributable standalone speedup. The table above reports the measured groups. The final documentation commit containing this inventory is identified by `git log -1 --format=%H -- docs/perf/HANDOFF.md`.

| Change | `sol/perf-candidate` | `sol/perf-baseline` | `sol/perf-harness` |
| --- | --- | --- | --- |
| perf(harness): measure server workloads with the scenario runner | `bfa8ce55eb` | `a4802a9c47` | `cf811904dd` |
| fix(pack): declare dependencies for Create add-ons | `4436a73c7c` | `36509c1664` | ? |
| fix(host): accept the Small Ships service namespace | `235041b56e` | `63249e4d5f` | ? |
| fix(alexs-mobs): configure caiman physics after registration | `ec46269ed9` | `3561424072` | ? |
| feat(storage): add a lossless Anvil and Pump converter | `3bfa5cd90a` | `89e4547d22` | ? |
| perf(harness): retain failed-run inputs and record exploration baselines | `162a20ecb7` | `599445bd85` | `46644c4e5e` |
| perf(pack): write and serve resource archives from disk | `d15c4ccf40` | `1772efebdf` | ? |
| perf(host): filter entity queries and use logical spawn caps | `4886daa47f` | `6d58919a6e` | ? |
| perf(content): index rendered blocks and track lifecycle by chunk | `445d771c99` | `0d6e84f2d8` | ? |
| fix(content): keep carrier priority for explicit outlines | `94304d0d73` | `6146746c8f` | ? |
| perf(harness): record companion traffic and verify TNT detonation | `874978fc76` | `ad87c93bf5` | `024c7ab63e` |
| fix(content): share carrier priority between terrain and single-state shapes | `448b4b764d` | `d8979c7bc4` | ? |
| docs(perf): record cave benchmarks and resume steps | `319a85ac0d` | `7918cfe3f3` | ? |
| test(pack): use the streaming writer in pack archive tests | `0ec5ae1803` | `38c900d4e3` | ? |
| docs(perf): record scoped tests and client reload timeout | `d36ffddcbf` | `1037b8edca` | ? |
| test(client): cover limestone overlay replacement in BUJA | `32b74f4839` | `7dd2f1a477` | ? |
| perf(harness): measure wire bytes by payload channel | `310dcd38ba` | `7cf3737479` | `7d706501f1` |
| test(perf): contain and count the mob workload | `84302c4090` | `07317e958f` | `4f82f4f2ff` |
| perf(companion): negotiate compact logical block snapshots | `66ac4b8ad2` | `1bf45492d5` | ? |
| test(perf): verify item floods persist throughout the sample | `749236208c` | `175f594da1` | `bd95d839c8` |
| docs(perf): record companion and Java exploration results | `6aa05d516a` | `f304a9394c` | ? |
| perf(harness): measure short play traffic bursts | `4951399d7c` | ? | `bfde3a3ed0` |
| docs(perf): track post-join traffic on the candidate branch | `048e2896d6` | ? | ? |
| perf(pack): include uniform-light storage candidate | `a6fc0a4d27` | ? | ? |
| perf(harness): time cold boot and restart at readiness | `85465a4020` | ? | ? |
| perf(pack): index shipped asset roots by namespace | `ab12644606` | ? | ? |
| fix(pack): stabilize registered item component order | `9e5fcfd629` | ? | ? |
| docs(perf): record production boot and pack hash baselines | `7d15de7c52` | ? | ? |
| perf(pack): skip overlay descriptor probes in empty namespaces | `53fd7ffadf` | ? | ? |
| feat(host): support paired player slot transactions | `372a3a74db` | ? | ? |
| perf(pack): reuse verified resource archives across restarts | `78270a602d` | ? | ? |
| perf(harness): record resource pack phase times and identity | `6bd4c4e976` | ? | ? |
| perf(pack): index namespaces in buffered asset jars | `dba5b1837e` | ? | ? |
| perf(harness): verify first login on reference servers | `655c964419` | ? | ? |
| docs(perf): record reference boots and post-join traffic | `2533dbbb05` | ? | ? |
| test(pack): use buffered release jars in the jukebox fixture | `7818e69626` | ? | ? |
| perf(host): stream native libraries during package extraction | `ab620b2611` | ? | ? |
| perf(pack): serialize shared shapes and carrier variants once | `273cb5c344` | ? | ? |
| perf(harness): report private memory alongside resident memory | `3badfd4344` | ? | ? |
| test(pack): cover distinct selection and collision shapes | `8c1c58bb1d` | ? | ? |
| perf(harness): attribute native callbacks and overlay tick time | `eb835bd161` | ? | ? |
| perf(registry): move staged state properties into block definitions | `e527d08f96` | ? | ? |
| fix(registry): transfer the registered wall sign identifier | `93766ed163` | ? | ? |
| docs(perf): record five Java boot pairs and factory timings | `7f0db33090` | ? | ? |
| perf(pack): negotiate gzip for first-time resource downloads | `612ab307b5` | ? | ? |
| chore(perf): pass host and companion validation on the candidate | `b699c3b1df` | ? | ? |
| perf(pack): reuse verified gzip downloads across server restarts | `848e0061f4` | ? | ? |
| test(client): verify the limestone overlay after a cached reconnect | `f1475334d9` | ? | ? |
| test(perf): synchronize factory belt setup with server ticks (WIP) | `1733ea06ae` | ? | ? |
| docs(perf): record first-download and reconnect measurements | `1828c1809e` | ? | ? |
| docs(perf): record measurements and post-join traffic coverage | ? | ? | `c1a18d86ce` |

Engine branches target `devmogged/mmc-engine:moddedmc`. The rebased branch includes the uniform-light change in addition to the six earlier changes.

| Change | `sol/perf-engine` | `sol/logical-mob-spawn-caps` |
| --- | --- | --- |
| fix(spawning): count logical mobs in their registered category | `c41c66523` | `3a6691948` |
| fix(spawning): use logical category for spawn distance | `01a2db923` | `c0af19d5a` |
| perf(registry): share state properties and stream saved IDs | `9b9e58ab4` | `7ebfce9ad` |
| perf(world): limit wide generation cells to their section | `66b1bfc36` | `d392c8d4f` |
| perf(registry): store state records in compact rows | `c1fd2ece6` | `0eac3c48a` |
| perf(protocol): encode consecutive logical block states as runs | `26c8e0350` | `7298751c3` |
| perf(world): share materialized uniform light arrays | `317000a59` | ? |

The indexed terrain/overlay changes collectively took the 30-second cave sample from 8.33 to 18.92 TPS and its peak from 1,607.74 to 1,424.34 MB. The namespace index and stable item ordering took the 32-archive boot pair from 132.93/87.34 s to 32.37/29.80 s and stopped the ZIP hash changing after restart. Skipping absent descriptors and verified ZIP reuse reached 22.99/18.87 s in a later pair. Streamed native extraction, shared shape serialization and the other changes through `eb835bd161` were measured together at 23.73/10.19 s in one pair. The later three-pair medians above include the comparison runs. Uniform light, per-mod fixes and individual registry rows have no isolated headline measurements.
