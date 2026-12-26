# Differential harness

The harness decides whether something is done. It runs one scenario against a **reference** server and a **subject** server and reports every difference. For vanilla behavior the reference is the official 26.3 server. For a port, it is the original mod on its own loader. The subject is a pack server built from this repo.

"It compiles", "the unit tests pass" and "it looks right in game" are not evidence of parity. A harness run with no unexplained differences is.

## Goals

- **Tick-exact.** The harness starts `pack-dev` frozen and freezes the Java reference through its console. Both advance with `/tick step <n>`, so "after 40 ticks" means the same thing on both.
- **Deterministic.** Scenarios turn off what neither side can reproduce, unless that behavior is the thing under test: `doMobSpawning`, `randomTickSpeed 0`, `doWeatherCycle`, `doDaylightCycle`, fixed seed, fixed spawn. A scenario that tests randomness compares distributions over many runs, not single outcomes.
- **No changes to the reference.** Vanilla runs unmodified. Everything the harness learns about the reference comes from its console, its saved world and a bot's packets.
- **Readable failures.** A mismatch names the position, the field, the reference value and the subject value, plus the scenario line that produced it.
- **Cross-platform and agent-friendly.** The Rust binary is in `engine/harness/` (crate `moddedmc-harness`). Output is human-readable by default and JSON with `--json`.

## Scenario files

These extend the existing `tests/scenarios` format. One step per line, `#` comments.

```
# tests/harness/redstone/repeater-chain.txt
seed 12345
area -32 60 -32 32 80 32           # region to compare (min xyz, max xyz)
gamerules deterministic            # the default set above
start
cmd fill -10 64 0 10 64 0 minecraft:stone
cmd setblock -10 65 0 minecraft:lever[face=floor]
cmd setblock -9 65 0 minecraft:repeater[facing=west,delay=2]
tick 2
cmd setblock -10 65 0 minecraft:lever[face=floor,powered=true]
tick 1
snapshot powered-1                 # compare now, under a name
tick 40
snapshot settled
bot join alice                     # bots use moddedmc-bot
bot alice use 0 65 0
tick 5
snapshot after-use
stop
```

Steps:

| Step | Meaning |
| --- | --- |
| `seed`, `area`, `gamerules`, `properties k=v` | Setup, before `start`. |
| `datapack-file <source> <dest>` | Stage the same bounded authored JSON datapack file for both stock headless servers before boot. See below. |
| `idmap <subject-id> <reference-id>` | Translate one fully qualified identifier for an oracle. Declare it before `start`. |
| `start` / `stop` | Start both servers frozen at tick 0 and wait until ready; stop both. |
| `cmd <line>` | The same console line on both. |
| `tick <n>` | `/tick step <n>` on both, then wait until both have finished. |
| `bot join <name>`, `bot <name> <action>` | Same bot actions on both (move, look, use, attack, place, inventory click). |
| `snapshot <name>` | Capture state on both and diff it (see below). |
| `expect <regex>` | A console line must match on both. |
| `probe <command>` | Run a query command (`data get block ...`, `execute if ...`) on both and compare the output text. This is how a port compares mod-specific values. |
| `allow <field-glob>` | Ignore a difference for this scenario, with a reason in a comment. Every `allow` is reviewed. |

## What a snapshot compares

1. **World.** `save-all flush` on both, then read the region files for `area` and compare per block position: block state, block entity NBT, and entity NBT (matched by type and position, not UUID). The subject is configured to save in Anvil during harness runs, so both sides go through the same reader (`pumpkin-nbt` and the Anvil reader). Always ignored: UUIDs, `LastUpdate`, `InhabitedTime` and other timestamps.
2. **Players.** Position, rotation, health, food, XP, effects and inventory for every bot, from the saved player data.
3. **Packets.** Optional (`snapshot <name> packets`): the normalized packet stream each bot received since the previous snapshot, compared by kind and payload, with entity ids remapped. Use this for things only the client sees (particles, sounds, block events).

## Packaged-only native scenario receipts

For a fresh native run that must not use the host's optional local release-JAR
resource fallback, use the console scenario runner with an explicitly pinned
host that implements `MODDEDMC_PACKAGED_ASSETS_ONLY=1` and an exact set of
prebuilt `.mmc` inputs:

```powershell
pwsh -NoProfile -File scripts/scenario.ps1 -Scenario tests/scenarios/m1-counter.txt `
    -RunDir run/packaged-only-new -Exe path/to/verified-pack-dev `
    -ModsDirectory path/to/prebuilt-one-package -RequiredMmcCount 1 `
    -PackagedAssetsOnly -Keep
```

Choose a scenario and package count that actually match. The run directory
must not exist, even with `-Fresh`. This mode never uses the scenario result
cache or discovers/hashes ancestor asset JARs, accepts only the declared
regular `.mmc` inputs at each normal boot (plus the host-created nonlinked
`mods/.cache/` extraction directory on later boots), removes inherited
`MODDEDMC_ASSET_JARS` from the child server environment, enables the
packaged-only host mode and preserves INFO/WARN logging in that child.
Do not use crash/recovery or a vanilla/reference server in this mode.

After ordinary scenario checks pass, the runner verifies the complete retained
`scenario.log` (the nonempty stdout/stderr lines with existing ANSI color
normalization), not the selected console expectations. Each observed boot
must have its own mode marker, native readiness and successful normal stop.
Any host local asset JAR admission or read-failure line anywhere in the log
fails the run. A successful receipt reports the complete boot count and
SHA-256 of those exact log bytes. Use `-Keep` to retain the log for inspection.

This is an opt-in provenance check for the **pinned host's local fallback
path** and the actual scenario log, not an audit of the package contents,
licenses, external behavior of arbitrary executables or graphical playback.
It never fetches original resources, and does not affect ordinary scenarios.

## Mod oracles

The original mod runs on its own MC version (Create 6.0.10 on NeoForge 1.21.1, Saints Dragons on 1.20.1), so world diffs against vanilla 26.3 aren't meaningful there. Port scenarios compare **mod behavior** instead:

- **Probes** of the mod's own block entity and entity data (`data get block <pos> Speed`, `data get entity ...`).
- **Ports keep the original mod's NBT field names and units**, so the same probe works on both sides. This also keeps the door open to importing worlds from the Java mod.
- Declare each renamed resource as `idmap <subject-id> <reference-id>`. Entries must be one to one. The harness translates whole IDs on the reference for `cmd` and `probe`, including IDs in quoted NBT values. It maps IDs in the reference feedback back to the subject spelling before comparison. The remaining probe text is compared exactly, and `expect` reads the raw console.

### Launch a mod oracle

Install the mod's dedicated server and its dependencies outside `run/`. Place a local JSON descriptor beside that install. This example uses Java 21 and the NeoForge argument file generated by the installer. [NeoForge server installation](https://docs.neoforged.net/user/docs/server/)

```json
{
  "minecraft": "1.21.1",
  "java": "C:/jdk-21/bin/java.exe",
  "args": ["-Xmx2G", "@libraries/net/neoforged/neoforge/21.1.219/win_args.txt"],
  "directories": {"libraries": "libraries", "mods": "mods"}
}
```

`java` can be omitted to use the Java executable on PATH. The executable and source directories resolve relative to the descriptor. Launch arguments run from the new reference directory, and the harness appends `nogui`. Use the loader's `unix_args.txt` on Linux. The harness links `libraries` and `mods` into each scratch server directory and keeps its world, properties, configs and logs local to the run. Windows uses a private copy when the account lacks permission to create directory symlinks.

```powershell
engine/target/pack/moddedmc-harness.exe run tests/harness-oracle/oak-boat.txt --reference oracle:cache/harness-oracle/create-neoforge-1.21.1/oracle.json --subject engine/target/pack/pack-dev.exe
```

Pass `--subject-mods <directory>` to link prebuilt `.mmc` packs into the subject's scratch `mods/` directory. Extraction and caches stay in that scratch directory. The oracle requires at least one console probe and rejects world, player and packet snapshots and bot steps. The two servers still freeze and verify exact tick deltas. Minecraft 1.20.1 lacks the required `/tick` controls, so the Saints Dragons reference needs a separately verified tick-control mechanism before it can run here. The runner uses the pre-1.21.11 gamerule names where applicable. [Minecraft 1.21.11 gamerule changes](https://www.minecraft.net/nl-nl/article/minecraft-java-edition-1-21-11)

On Windows accounts without symbolic link privileges, the harness copies the
oracle libraries and mods into each scratch run. Use ordinary files and
directories in the installation. A junction or symlink in a copied tree
stops staging. On every platform the harness checks that the scratch
directory is outside both source trees before staging either of them.

### Reference client bootstrap (Create)

The separate `reference-client-testkit/` Gradle project pins Minecraft 1.21.1,
NeoForge 21.1.219, Java 21, ModDevGradle 2.0.107 and Gradle 8.14.3. It loads
the exact Create 6.0.10 release jar from the server oracle above (including
its bundled dependencies), not a rebuilt Create source tree. Use the oracle
descriptor's Java 21 JDK and the cached release jar. `-OracleDir` overrides
the default shared `cache/harness-oracle/create-neoforge-1.21.1` installation.
Mojang assets and NeoForm artifacts are cached by Gradle; game files, the
test build output and screenshots stay under ignored `cache/`.

```powershell
# Download/compile without opening a graphical client:
powershell -NoProfile -File scripts/reference-client.ps1 -RunDir cache/ref-preflight-01 -PrepareOnly
# One isolated title-screen smoke, automatic screenshot and shutdown:
powershell -NoProfile -File scripts/reference-client.ps1 -RunDir cache/ref-smoke-01 -BootstrapSmoke
```

Choose a new run directory each time. The graphical smoke acquires the
shared machine-wide client slot, generates its own private token and starts
the Gradle/JVM tree inside a Windows kill-on-close job. The test-only mod is
not part of the companion or oracle server. It disables the NeoForge early
splash window, creates an invisible GLFW window with focus disabled and
prevents desktop mouse grabbing. Both profiles stop if a frame reports a
visible or focused window. Screenshots come from the main render target.
The isolated game options set render
distance 6, 1280x720, 60 FPS and no pause on lost focus; the smoke waits for
the title controls to finish fading in, observes GLFW focus each rendered
frame, writes `screenshots/bootstrap.png` and shuts down.

On the Windows development machine the reference smoke captured the actual
Minecraft 1.21.1 / NeoForge 21.1.219 title screen with six mods loaded; the
log identified Create 6.0.10, Flywheel 1.0.6 and Ponder 1.0.82, and printed
`REFERENCE BOOTSTRAP PASS: Create 6.0.10, 1280x720, focusObserved=false`.
Startup emitted the vanilla missing goat-horn sound and emissive shader
sampler warnings. The same launcher now accepts the authenticated v1 wire
protocol when invoked by the harness (which owns the client slot). It
shares the Fabric adapter's transport, JSON codec and pack-manager probe.
The reference client can join the loopback oracle, drive real key mappings,
inspect a native container, capture its framebuffer and report frame/JVM
metrics. Its initial render probes are deliberately limited to Create's
small shaft and cogwheel: the actual Flywheel model and rotation instance
are observed using the shader's frame clock. The pinned indirect backend's
live instance pages are recognized separately from hidden/deleted handles.

In-world development smoke on Create 6.0.10: both exact partial-model IDs
(`create:block/shaft`, `create:block/cogwheel`) and both 20-client-tick
rotation-change assertions passed; requesting the cogwheel model at the
shaft position failed. A real right-click opened `Brown Toolbox`, whose
68 slots and empty cursor were observed; its screenshot showed the original
toolbox layout. The framebuffer was 1280x720 and the client shut down.
These are reference-only observations, not a claim of differential parity.

### Original Legendary Monsters client

Use the same Java 21 and NeoForge 21.1.219 setup in a separate
`cache/harness-oracle/legendary-neoforge-1.21.1/` directory in this worktree.
Run the NeoForge installer with `--installServer` in that directory. Save the
descriptor above as `oracle.json`, with your Java 21 JDK path. Install only
`mods/legendary_monsters-2.2.4 MC 1.21.1.jar`. The release declares version
`1.21.1` in its mod metadata. The launcher pins the release by SHA-256 and
the test client verifies the mod ID and declared version before connecting.

```powershell
powershell -NoProfile -File scripts/legendary-reference.ps1 -RunDir cache/lm-preflight-01 -PrepareOnly
engine/target/pack/moddedmc-harness.exe client tests/oracle/legendary-monsters-flame-drifter-model.txt `
    --subject oracle:cache/harness-oracle/legendary-neoforge-1.21.1/oracle.json `
    --client-launcher scripts/legendary-reference.ps1 --port 25654 `
    --startup-timeout-ms 750000 --run-root cache/lm-reference-01 --json
```

Choose a free port and fresh directories. The launcher compiles only the
selected release's client hooks. Create, Flywheel and the kinetic probes
stay out of this run. The client loads the original assets locally and
waits for resource loading to finish. Inspect the front, idle and side
captures in the report. For a comparison, use the same camera poses, sky,
lighting and tick intervals with the packaged mod on the 26.3 server.
A successful reference capture alone establishes no visual match.

### Graphical Create differential

Build the harness and native server from the current tree, and package
`create.mmc` into a directory containing only Create. Install the pinned
NeoForge server oracle in the shared repository cache as above. From the
repository root run the two clients sequentially (Windows):

```powershell
powershell -NoProfile -File scripts/client-compare.ps1 `
    -Harness engine/target/pack/moddedmc-harness.exe `
    -Subject engine/target/pack/pack-dev.exe -SubjectMods target/mods `
    -Port 25650
```

The default scenario is `tests/client/create/differential-kinetics-toolbox.txt`.
Use an unused game/adjacent resource-pack port pair. The harness owns the
single machine-wide graphical slot separately for each run, starts each
isolated server and client, and cleans up their owned process trees. The
reference uses the pinned original Create jar; the subject uses the same jar
for its licensed resource assets. Neither uses a personal Minecraft profile.
The oracle has local mod assets rather than a downloaded server pack; the
scenario observes completed reloads and then checks the actual rendered models.

The fixture drives a shaft and small cogwheel from a creative motor, checks
their mapped model IDs (`idmap`) and observed rotation changes, and opens a
Brown Toolbox through an actual right-click. The menu comparison checks a
toolbox title, the full nonempty item totals (including five iron ingots) and
the carried stack, rather than comparing raw slot numbers or screen classes.
It records both clients' frame and JVM metrics. Exact model identities are
checked on their respective versions, not merely inferred from block names.
The runner applies `idmap` to whole resource IDs in oracle console commands
and exact JSON argument values (including `assert_result` expectations),
while retaining the reference's actual observed IDs in its report.

Released Create 6.0.10 suppresses its kinetic render speed when the server is
frozen, including during explicit tick stepping. The graphical fixture opts
into a bounded wall-clock visual window with `live 120000` and closes it with
`freeze`. Both isolated servers run normally during this window; the report
records the actual live tick counts, which need not match. Client commands
are deadline-limited and failures trigger cleanup. Frozen steps outside the
window still require exact game-clock advancement. Headless scenarios cannot
use live windows.

The subject and reference reports are retained separately under
`target/client-differential/subject` and `target/client-differential/reference`.
The graphical runner uses compact scenario and run directory names to leave
room for NeoForge's relative Java argument file on Windows. Keep the repository
checkout and any custom `--run-root` reasonably short; legacy long-name report
directories remain readable but are not pruned with the new layout.
The subject run's `differential/comparison.json` includes semantic checks and
metrics from both clients, plus a labeled side-by-side PNG for each retained
frame pair. Recompare existing reports without starting clients with
`-SubjectReport <path-to-report.json> -ReferenceReport <path-to-report.json>`.
The original scenario lines must still match both reports. `-Scenario` can
select another fixture; `-MenuTitlePattern`, `-MenuItem` and `-MenuCount` set
the shared menu expectation for that fixture.

The default fixed-camera tolerance is 0.15 blocks and one degree; the image
diagnostics report mean absolute RGB error (normalized to 0–1) and the
fraction of pixels with any channel differing by more than 32/255. The default
review thresholds are 0.15 mean error and 0.35 changed-pixel fraction, adjustable
with `-MeanTolerance`, `-ChangedTolerance` and `-ChannelTolerance`. These are
diagnostics, not proof of visual equivalence: every image pair stays
`MANUAL_REVIEW`. Exit 1 signals a failed assertion, incompatible camera or
invalid evidence; exit 2 signals a blocked run or a completed comparison still
requiring visual review. Inspect `semantic_status` and the individual frames
before marking a visual acceptance item complete. The synthetic comparator
controls run with `powershell -NoProfile -File scripts/test-client-compare.ps1`.

Cross-version comparisons must keep equivalent camera positions, view angles
and semantic assertions. Different lighting, UI layout, render pipelines and
version-specific models mean exact pixels and screen class names are not
portable assertions. In particular, original Create uses Flywheel partial models
and a different Toolbox layout; the subject uses its own display models and
menu. Saints Dragons on 1.20.1 needs a separate pinned loader/JDK, a matching
client-testkit adapter with renderer/animation observations, release assets,
ID maps, and independently verified server-tick control. Do not use the
Create launcher or assume its rotation probe applies to that release.

## Running it

```
moddedmc-harness run tests/harness/redstone/repeater-chain.txt \
    --reference vanilla:D:/mc-ref/26.3/server-bundler.jar \
    --subject engine/target/pack/pack-dev.exe
moddedmc-harness run-all tests/harness --reference ... --subject ...   # summary table
```

The reference jar never goes into the repo. Each machine points at its own copy. The harness prewarms the vanilla bundler under the jar's adjacent `META-INF` directory, shared by both servers and all workers. Place the jar in a writable cache outside the run directories. Each scenario gets its own ports and world.

### F2 implementation

Build the harness and its bot from the repository root. Use the provided or separately built `pack-dev` for the subject.

```powershell
$env:PUMPKIN_MINECRAFT_SERVER_JAR = 'D:/mc-ref/26.3/server-bundler.jar'
cargo build --manifest-path engine/Cargo.toml --target-dir engine/target --profile pack -p moddedmc-harness -p moddedmc-bot
engine/target/pack/moddedmc-harness.exe run-all tests/harness --reference vanilla:D:/mc-ref/26.3/server-bundler.jar --subject engine/target/pack/pack-dev.exe --jobs 2
engine/target/pack/moddedmc-harness.exe self-test --reference vanilla:D:/mc-ref/26.3/server-bundler.jar
```

`--bot` overrides the bot executable next to the harness. `--run-root` overrides `run/harness`. Each started run saves its JSON to `report.json` inside the scenario directory. Successful runs remove their checkpoint directories and keep the report. Use `--keep` to retain consoles, bot logs, captures and worlds after a pass. Differences and run errors retain the checkpoints for diagnosis. `run-all` finds `.txt` scenarios recursively and prints in path order. The default worker count is half the available logical CPUs, with a minimum of one. `--jobs` accepts up to the available CPU count.

Exit 0 means every check passed. Exit 1 means at least one unexplained difference. Exit 2 means a parse, launch, synchronization or snapshot error prevented a verdict and no mismatch was recorded. JSON carries the scenario and error separately from the mismatch and allow records. The `self-test` command passes only when the identical run matches and the deliberate mutation produces the exact expected mismatch.

### Graphical client run infrastructure

The subject and reference graphical adapters share `moddedmc_harness::client_run` and `client_process`. Acquire the machine-wide client slot before launching a graphical client and hold it until both client and server have stopped and evidence has been collected. The Windows lock is `%PUBLIC%/moddedmc-harness-client-slot.lock`; on Unix it is `/tmp/moddedmc-harness-client-slot.lock`. The OS releases the lock on process death, so the file's existence alone does not indicate a busy slot. An occupied or inaccessible slot blocks a run. Launchers must supervise their own JVM so a forcibly stopped harness does not leave a graphical client behind.

Run evidence lives under an ignored target directory, isolated by scenario and run ID. The launcher gets a separate new directory under ignored `cache/client-runs`; copy its client log, crash reports and screenshots into the run's evidence before removing the game directory. Retain the latest three run directories per scenario. Reports record each step's status, elapsed time, result and artifact paths; FAIL takes precedence over BLOCKED, NOT_RUN and MANUAL_REVIEW. Only PASS exits 0, an assertion or operation failure exits 1, and other incomplete verdicts exit 2. Unavailable measurements are JSON null. Process RAM is working-set/RSS bytes; CPU is sampled as a percentage of available logical CPU capacity. NVIDIA device utilization and VRAM are device-wide samples, not attributed to the Minecraft JVM. These shared utilities are infrastructure for the graphical runner; they do not by themselves execute a Minecraft scenario or prove rendering parity.

### Running a subject client scenario

Use the 26.3 Fabric testkit launcher with the `client` subcommand. It starts the subject server in an isolated run directory, takes the shared client slot, launches the offline `TestClient`, executes the client steps and writes `report.json` with the captured logs, crash reports and screenshots. The client launcher uses its own game directory under ignored `cache/client-runs`; it never uses a personal launcher profile.

```text
seed 12345
area 0 -64 0 0 319 0
start
cmd setblock 0 64 0 minecraft:stone
client join
client assert_model {"pos":[0,64,0],"expected":"minecraft:block/stone"}
stop
```

When a static block can use either a baked body or a display, use
`client assert_block_part` with the exact `expected` model and `display` ID.
By default this also measures surface skylight. For a model whose particle
sprite never occurs on a face, request `"lighting":false` to check identity
without sampling light. Either skylight bound always requests a measurement.

Use `client read_screen {"include_layout":true}` to include each menu slot's
`pos` (the two pixel offsets from the top left of the panel) and `active`
flag. Check both a visible slot and any intentionally hidden slots when
testing a custom layout.

Run it from the repository root with `engine/target/pack/moddedmc-harness.exe client <scenario> [--json]`. The default subject is the sibling `pack-dev` executable. `--subject <exe>` selects another Pumpkin build, `--subject-mods <directory>` stages prebuilt `.mmc` packs, `--client-launcher <path>` selects a launcher, `--run-root <dir>` changes the report directory, and `--uncapped` removes the 60 FPS cap for a performance run. `--port` selects the isolated server port; the default is 25660. The report directory is under ignored `target/client-runs` by default, while disposable game files are removed after artifact collection. Only the latest three reports per scenario are retained.

**Windows: world fails to open in a nested checkout.** If the server prints `Could not open world content` with Windows `os error 3` after registering content and the client run blocks before joining, retry the same scenario with a short, writable `--run-root` dedicated to this test. For example, append `--run-root "C:\moddedmc-test\runs"` to the same command. Do not point it at an existing world or the regular Minecraft game directory.

In [#3139](https://github.com/devmogged/moddedMC-rust/issues/3139), the default generated world path was 215 characters. The same binaries, mod archive, scenario, launcher and port passed all 95 steps with a shorter run root. That is a workaround for this symptom, not a general Windows path-length limit. If it still fails, keep both startup logs and the full run paths in the report.

Scenario steps use `client <command> [JSON object]`; `timeout_ms` is harness metadata and is removed before the command reaches the testkit. `client-step <server-ticks> <command> [JSON object]` advances the frozen server while the client operation is pending. `teleport` is a harness-side server command followed by a client position wait. `client camera {"pos":[0.5,150,-3.5],"yaw":0,"pitch":30}` is one step for a fixed shot: the server teleports the player's feet there with that rotation, then the client waits until the first-person camera has settled. Use it before every screenshot you compare across runs. `join`, `reconnect`, `wait_resource_pack`, `camera`, `wait_chunks` and `screenshot` default to a 60 s timeout because a cold client builds terrain slowly; other commands default to 10 s.

For multiplayer scenarios, `bot join <name>` joins a headless peer to the same isolated subject; `bot <name> <action>` uses the comparison runner's fenced bot actions. The default bot executable is the harness's sibling `moddedmc-bot`; select another with `--bot <exe>`. The graphical player is always `TestClient`. Peers are stopped before each server restart and must be explicitly rejoined afterward. See `tests/client/harness-peer.txt`.

Declare `world-file <source> <dest>`, `config-file <source> <dest>` or `client-config-file <source> <dest>` before `start`. For a scenario in `tests/client/`, `config-file ../fixtures/example/settings.toml example/settings.toml` stages a copy at `server/config/example/settings.toml` in that run. `client-config-file` instead stages the file in the isolated client's `game/config/` before the JVM starts. The source is relative to the scenario and must resolve to a file under `tests/`. The server runner `scripts/scenario.ps1` accepts the same `config-file` step and stages the fixture under its run directory's `config/`. Use a unique `/`-separated destination relative to the appropriate run's `world/` or `config/` directory. The combined limit is 16 files of up to 64 MiB each. The harness copies fixtures before the first boot of the corresponding process. After start, `config-update <source> <dest>` replaces only a server file already staged by `config-file`; the graphical harness requires a frozen server. This does not reload any settings by itself, so the scenario must exercise the actual game reload. `restart` reuses the run's copies, including any changes the server made. A new run copies the original fixtures again.

Use `expect-startup <regex>` in a subject client scenario to consume a real pre-ready console receipt from the current server process, including after `restart`. Its separate cursor never searches scenario preparation, later gameplay, or an earlier boot; ordinary `expect` keeps its existing unread console window.

Use `expect-reply <regex>` immediately after an authored read-only `cmd` (accepted by the existing `probe` query rules) or `probe` in a subject client scenario for a known synchronous one-response query, such as an exact game clock or selected inventory slot. It is not an attribution guarantee for arbitrary asynchronous or no-response commands. The entire already-fenced, normalized output must contain exactly one text line, which must match the regex. Empty or multi-line output fails even if one line would match, because console feedback can interleave within a fence. Comments may separate the command from its assertion, but no other action or second `expect-reply` may intervene. It does not issue another console command, advance ticks or search asynchronous history; use ordinary `expect` for asynchronous messages. The preceding command’s complete normalized fenced output is retained in the report, and the server process console log retains the raw feedback.

Disconnect before `restart`; `reconnect` uses the prior server address. For Pumpkin real-client scenarios that need durable inventory transactions or retained player inventory after restart, declare `properties save-player-data=true` before `start`. Player data remains confined to the isolated world. The default is false for real-client runs and true for headless comparisons. The explicit boolean property overrides the Pumpkin default and does not change vanilla/oracle server behavior. Client assertions report the testkit's observation and do not by themselves establish visual parity. Unavailable metrics remain null in JSON.

**Timing and snapshots.** Ready, freeze and the first readable game clock establish each side's scenario tick 0. Both vanilla and Pumpkin report step acceptance. Their `tick query` continues to say frozen during a step, so the harness also polls `time query gametime` to the exact requested relative value. An overrun, a stalled clock or a failed freeze fails the run. The harness checks both clocks again before each subsequent step or capture. Startup uses seed 12345 unless overridden, a fixed world spawn at `0 150 0`, respawn radius 0, and the four deterministic game rules. The comparison area is force-loaded and checked before any scenario command.

Pumpkin's `Saved the game` can precede its async Anvil writes. Each snapshot sends `save-all flush`, waits for confirmation and captures live player saves, then gracefully shuts down both sides before opening their region files. Every later checkpoint replays the same prefix from fresh worlds. Earlier snapshot steps still issue the save command. Console assertions in a prefix are reported at their first checkpoint. The on-disk reader fails on missing or partial terrain and malformed NBT. An absent entity region represents an empty entity set.

**Comparison rules.** `area` is an inclusive overworld block box within the 26.3 build height, capped at 256 chunks and 1,048,576 blocks. Entity anchors lie in the corresponding half-open spatial box. Block palettes use the vanilla 26.3 default-state strings and `id/properties` maps or Pumpkin's `Name/Properties` maps. Comparison fills known default properties from the generated 26.3 registry and retains explicit properties and unknown identifiers. Entities with the same type and position within `1e-6` per axis are matched as a multiset, preferring equal payloads before reporting mismatches. NBT compound key order is immaterial, list order and tag types are retained, and only doubles use the tolerance.

The default ignored NBT keys are `UUID`, `UUIDMost`, `UUIDLeast`, `LastUpdate`, `InhabitedTime` and `LastPlayed`. Gameplay timers and missing-versus-present tags are compared. Player checks cover position, rotation, dimension, health, food, XP progress and totals, effects, inventory, ender items, equipment and held slot. `allow` requires an inline explanation and matches full field paths such as `block_entity.keepPacked`. The report lists every allowed difference and its reason.

**Scenario input.** `properties` accepts shared settings for difficulty, gamemode, hardcore, view distance, simulation distance, spawn protection and player limit. The harness owns ports, seed, world directory and test networking. `probe` supports read-only console queries and compares their full feedback, including error text, after removing log prefixes. `expect` consumes a matching line from each server's unread scenario console output. Console fences read a reserved empty storage path and keep their own output out of comparisons. The harness waits for a server acknowledgement before returning from bot join, so a console teleport can follow safely. Bots support `await-teleport`, `use x y z`, `place x y z` and `break x y z`; use and place target the top face. Placement and breaking require a server sequence acknowledgement. The baseline additionally probes the changed block so an acknowledgement alone cannot pass the test.

**Packet windows.** A snapshot with the `packets` suffix requires a joined bot. Every snapshot in that scenario closes a packet window with a reserved `tellraw` marker that the bot acknowledges after receiving earlier packets. An ordinary snapshot discards that window after updating the entity map. The first window starts when the bot enters the play state. The harness compares the order, count, kind and normalized payload of the remaining packets. It fails if capture exceeds 32 MiB in one window.

The entity map binds the login entity to the observing player. Spawned entities are matched by entity type, exact spawn coordinates and occurrence at those coordinates. The map follows observed removals and survives snapshot boundaries. The decoder remaps packet-level entity references, including passengers, damage sources and projectile owners, and strips the spawn UUID. References to unseen entities and IDs embedded in opaque metadata retain their original wire values. Sound seeds, teleport acknowledgement tokens and the absolute game clock are omitted. Empty clock heartbeats are dropped. Clock updates and relative tick checks remain.

Capture excludes block acknowledgement tokens, keepalive and ping traffic, bundle and chunk batch delimiters, initial chunk and biome blobs, and recipe and tag registry broadcasts. Block updates, standalone light updates, particles, sounds, entity packets, inventory and other play packets are retained. Large difference values have a byte preview and SHA-256 digest. Inserted or missing packets can shift subsequent indices.

**Player actions.** Use `bot alice move x y z` for absolute feet coordinates and `bot alice look yaw pitch` for rotation in degrees. To aim a raycast from the bot's current eye position, use `bot alice look-at 0.5 150.2 0.5` before `bot alice use-item main`. `bot alice attack minecraft:pig x y z` selects one visible entity by its type and spawn anchor within `1e-6` on each axis. Missing or ambiguous targets fail the step.
Use `bot alice attack-dragon-part 3 x y z` to attack the body of a dragon selected by its spawn anchor. Part offsets 1–8 address the head, neck, body, three tail segments and two wings, in that order.

`bot alice interact minecraft:oak_boat x y z main` right-clicks a visible entity using the same spawn anchor. Use `expect riding minecraft:oak_boat` to check the client's passenger list and `input sneak` to dismount. `expect riding none` verifies the dismount. With local physics enabled, the controlling passenger steers boats and saddled horses with the directional keys. A saddled pig moves in the rider's look direction while the rider holds a carrot on a stick. Check accepted vehicle movement with a server probe. Wait for a position update, or teleport explicitly, before resuming the bot's own position assertions after dismounting.

For both `interact` and `use-entity`, append three coordinates after the hand to click a specific part. For example, `bot alice use-entity interaction 12 100 34 main 0 1.6 -3` finds the interaction entity near the world anchor and sends a hit 1.6 blocks above and three blocks north of its origin. The offset defaults to zero.

Use `bot alice use 2 151 1 west main` to click the middle of the west face. The defaults are `up main`. Either hand, `main` or `off`, also works with `use-item` for items used in air. Hit targets are explicit so a test can exercise exact placement without camera ray picking.

Use `bot alice dig start 2 151 1 west`, advance the server by the intended mining time with `tick`, then send `dig finish` or `dig abort`. The bot remembers the block and sends the matching client action. The scenario chooses the timing for its tool, block and effects. `break` remains the one-packet Creative shortcut. For items such as bows, `use-item main` starts held use and `release-item` releases it after the chosen number of ticks.

**Inventory.** `bot alice inventory-click 36 left` clicks a slot in the active menu, using its latest server revision. Use a vanilla item ID such as `minecraft:oak_log` in place of the slot number to click the first matching stack in the player's main inventory or hotbar. Buttons are `left`, `right`, `shift-left`, `shift-right`, `swap-0` through `swap-8`, `double`, `drop`, and `drop-stack`. The bot predicts an empty cursor and consumes server corrections for stacks and cursor. `inventory-close` closes the active container. `hotbar 2` selects hotbar index 2. Assert on the active menu with `expect slot 38 minecraft:stone 2`, `expect cursor minecraft:air 0`, or `expect item minecraft:oak_planks` to find a stack anywhere in the player inventory. Use `expect inventory-within 5 menu 45` to wait until an open container has received its initial 45 slots, including the player's 36. This distinguishes a newly opened single row from an empty player slot. For a live server, `expect inventory-within 30 item minecraft:oak_planks` (also accepts slot, cursor, or tracker assertions) waits for the observed state for up to 30 seconds. Use it when a follow-up click depends on a server update. It does not advance frozen server ticks. Use client-visible item IDs. In the player's inventory menu, slots 36–44 are the hotbar and slot 45 is the offhand.

**Local movement.** `bot alice physics manual` enables local movement in a frozen scenario. Use `bot alice physics-tick 1` to advance one **client** tick without advancing the server. Interleave this with `tick 1` when an interaction needs the server and client to react to each other. Follow a console teleport with `bot alice await-teleport` before stepping. Use `bot alice expect pos x y z within d` or `bot alice expect vel x y z within d` to check feet position or velocity using Euclidean distance. The assertion runs on both bots and fails the scenario on either side. A manual tick fails if the bot has not received its current chunk.

After the player dies, use `bot alice respawn` followed by `bot alice await-teleport` before checking their spawn position or inventory.

**Stonecutter.** Wait for the input in slot 0, then use `bot alice stonecut quark:black_shingles_slab 2` to select the matching button in the received Java 26.3 recipe list. Check `bot alice expect inventory-within 5 slot 1 quark:black_shingles_slab 2` before taking the stack. Slot and cursor assertions accept a custom item model or the vanilla carrier ID. Use server inventory data to verify the actual modded item. See [generated release checks](PORT-IMPORT.md#check-a-stonecutter).

Use `bot alice input forward sprint` to hold keys until the next input command. Keys are `forward`, `back`, `left`, `right`, `jump`, `sneak` and `sprint`. `input none` releases them. `fly on` and `fly off` toggle granted creative flight. When flying, `jump` ascends and `sneak` descends. Held input affects local travel when physics is enabled. It also reaches the server immediately so steps such as `input sneak` followed by `use` can test a sneak-click.

For a live server using `scripts/scenario.ps1`, send `bot physics on` to run local ticks at 20 Hz. Send `bot expect pos x y z within d`, then check for `^\[bot\] expect pos ok` with the script's log assertion. The matching velocity marker is `^\[bot\] expect vel ok`. Physics starts disabled so older scenarios with fixed positions keep their existing timing. `physics off` disables it again.

To check a block display's clientbound state, use `bot expect entity minecraft:block_display near x y z within d state minecraft:block[prop=value] count n` and look for `^\[bot\] expect entity ok`. The state comes from entity metadata.

Use `bot expect entity-within 5 minecraft:cow near 1 70 3 within 2 linked-to self count 1` to check a lead held by that bot. For a visible holder, replace `self` with a second location, for example `minecraft:leash_knot near 2.5 70.5 3.5 within 1`. The holder must match the entity ID from the link packet. Use `detached` in place of `linked-to ...` to require an explicit unlink packet. An unseen link, despawn or world change cannot satisfy that check.

**Client view.** Use `bot alice expect entity minecraft:item_display near x y z within d` to require at least one tracked entity within the radius. Append `count n` for an exact count, including zero. The position is the endpoint of the most recent movement packet. Use `bot alice expect block x y z minecraft:oak_log[axis=x]` to read the received chunk and block updates. A bare block id checks the type. Bracketed properties are exact constraints on that type. A modded block on a stock connection is checked by its vanilla carrier id and properties. The game client must have received the relevant chunk.

**Particle packets.** Start a per-viewer observation window with `bot alice particles-clear`, advance the server with `tick n` (and perform any triggering actions), then use `bot alice expect particle minecraft:flame near x y z within d count 20`. The count is the packet's particle count, not the number of packets. Append `offset dx dy dz speed sx sy sz within tolerance` to constrain both motion vectors, and/or `packets n` to require exactly that many matching packets (including zero for a distant viewer). Without `packets`, at least one match is required. Numeric particle IDs are also accepted. Each assertion covers packets since the last clear; use a new clear to start the next tick window. These checks establish delivery to the named bot, not rendering.

In a live scenario omit the bot name and check the corresponding `^\[bot\] expect entity ok` or `^\[bot\] expect block ok` line.
Use `bot expect block-within 30 64 300 16 minecraft:air` when the block depends on a chunk packet still in flight. Even an air assertion requires the bot to have received the chunk. The [view border scenario](../tests/scenarios/host-visible-chunk-border.txt) fixes the seed, view and simulation distances in its header. Explicit options to `scenario.ps1` override these defaults. After the final stop, `reject-log` checks all boots, including lines consumed by earlier assertions.
Use `bot expect entity-within 30 minecraft:villager near x y z within d` when the next action depends on receiving the entity's spawn packet. The timeout does not advance frozen server ticks.

The action fence sends a block action at a position beyond the world border. Both servers acknowledge it on the same ordered play connection after earlier actions. Attack and clicks also fence before selecting the target or menu. These acknowledgements confirm processing. Use probes or snapshots to check the result, including failed moves or attacks that correctly do no damage.

Cross-version mod-oracle launch and ID maps are open work.

### Frozen server fixtures

In a `scripts/scenario.ps1` fixture, use `start frozen` when the first game tick matters.
The runner sets `MODDEDMC_HARNESS_START_FROZEN=1` for that pack-dev process only.
Use it again after `stop` to reopen at the saved world age. Check
`time query gametime` before and after each `tick step`, as in the
[trader deadline fixture](../tests/scenarios/easy-villagers-auto-trader-deadline-reopen.txt).
Ordinary `start` keeps the caller's environment. A startup failure also reports up to
three recent server errors from that boot in the importer result.

## Done means

A system or port is done when its scenario set passes with no unexplained `allow`, and it also passes the performance gates in [ROADMAP.md](ROADMAP.md).

## Saved biome comparison

Use `compare-biomes` on two stopped servers with saved Anvil overworlds. Supply the two run
directories followed by the inclusive block box. The harness compares every intersecting
4×4×4 biome cell by registry name, including datapack IDs, and reports differences in quart
coordinates. A mismatch returns exit code 1. Missing or invalid chunk data returns exit code 2.

```powershell
engine/target/pack/moddedmc-harness.exe compare-biomes run/reference run/subject 0 -64 0 31 319 31
```

## Saved light comparison (#2678)

Use `compare-lights` with **stopped, trusted 26.3 Anvil saves** and the two
region directories, followed by an inclusive block box (at most 65,536
voxels). This diagnostic reads actual saved data, not reconstructed or
client-predicted lighting. Every requested chunk must be Full, carry matching
stored coordinates, DataVersion 5023 and an explicit true `isLightOn` byte.
Every sampled section must include a valid saved block palette and both
2,048-byte `SkyLight` and `BlockLight` arrays. Air is read from its actual
palette, not inferred from a missing section. Missing (including omitted
uniform arrays), malformed or non-light-ready data is **unverified**, never
silently interpreted as zero or 15. The reader uses the existing Anvil region handle (which requires write permissions),
but does not generate terrain, save chunks or repair the region.

Only compare light when every sampled voxel's normalized saved block state
agrees. The tool reports each channel's actual value range and count of
mismatches, with up to 20 differing positions. Exit code 0 means the explicit
sampled geometry and both light channels match, 1 means actual sampled light
differs, and 2 means data/geometry could not be verified. A match does not
prove all light propagation, unsampled terrain, runtime packet delivery,
cold-neighbor convergence, or client rendering.

The first [matched-stock attempt](https://github.com/devmogged/moddedMC-rust/actions/runs/51929892181/job/160556673991)
on source `eade4293` and engine `876ed03c` stopped before comparing the saved
light arrays: the Java raw-console expectation was not matched at two points.
There were no reported block-field differences or allowances. The strict
fixture receipt now accepts native plain feedback and the established Java
`System chat:` format, with synthetic controls for both parsed expectations.
That source-only receipt correction has not had a new paired gameplay run.
The fixture and the broader #2678 lighting comparison remain unqualified.

The no-mod [saved-light fixture](../tests/harness/saved-light-propagation.txt)
clears a padded, fully loaded high-altitude arena up to the build ceiling on both servers, constructs
a roof and two emitters, removes one emitter after measured ticks, and keeps
the other across a chunk boundary. The single stopped checkpoint compares
the actual blocks in the entire constructed area. Use an already provisioned,
verified stock 26.3 server JAR and a matching native host; no reference
download or GUI is required for the fixture itself. Do not pass
`--subject-mods`.

```sh
moddedmc-harness run tests/harness/saved-light-propagation.txt \
  --reference vanilla:/approved/26.3/server.jar --subject /built/pack-dev \
  --bot /built/moddedmc-bot --keep --json
moddedmc-harness compare-lights \
  <report-directory>/checkpoint-1/reference/world/dimensions/minecraft/overworld/region \
  <report-directory>/checkpoint-1/subject/world/dimensions/minecraft/overworld/region \
  0 296 0 31 303 15
```

Check the harness report itself for no errors, differences or allowances
before comparing the stopped light arrays. The inner two chunks intentionally
contain both shade and mixed block light. Single-voxel comparisons can also
report the actual level at the retained emitter (15,299,8), across its seam
(16,299,8), at the removed emitter (28,299,8), open sky (1,301,1) and under the
roof (16,301,8). Record both artifacts' exact source/hash and any missing-data
refusal or true mismatch; do not call a skipped or incomplete snapshot parity.

## Authored headless datapack fixtures (#7)

The headless comparison runner accepts `datapack-file <source> <dest>`
before `start` only for non-oracle real-server pairs without subject mods.
It does not enable the graphical client's `world-file`, `config-file` or
`client-config-file` setup in headless scenarios. The source must resolve
to an existing regular file under the scenario's canonical
`tests/fixtures/` directory. Destinations are unique, relative lowercase
plain paths of the form `<pack>/pack.mcmeta` or
`<pack>/data/<namespace>/...json`. Every pack needs both metadata and a JSON
resource. Files must be JSON objects with matching extensions (metadata
must include a pack object); at most 16 files, 1 MiB per file and 4 MiB total.
This is a trusted authored fixture scope, not arbitrary datapack loading or
validation of all Minecraft resource schemas. No JAR/ZIP archives,
arbitrary world/config files or external fixtures are staged.

The runner resolves and reads all selected bytes once, before starting
either server. Every fresh checkpoint stages those exact bytes in each
server's new `world/datapacks/` tree without overwriting a pre-existing
world. Neither server can change the other's staging inputs.

The [synthetic Nether portal override](../tests/fixtures/ruined-portal-override/probe.txt)
keeps the stock setup's values except `replace_with_blackstone: false`.
It uses seed 20261120, requests the portal nearest (80, 48), checks the actual seed and that the
authored pack is enabled and force-loads a bounded Nether region.
It is deliberately outside `tests/harness/` run-all discovery. The
source/parser/staging controls are ordinary tests; the separate measured
generation comparison below has a matching material witness but remains
red over the full sampled box. Refs #7.

With an already provisioned verified stock 26.3 server JAR and matching
native host, the manual procedure is:

```sh
moddedmc-harness run tests/fixtures/ruined-portal-override/probe.txt \
  --reference vanilla:/approved/26.3/server.jar --subject /built/pack-dev \
  --bot /built/moddedmc-bot --keep --json
moddedmc-harness compare-portal-materials \
  <report-directory>/checkpoint-1/reference/world/dimensions/minecraft/the_nether/region \
  <report-directory>/checkpoint-1/subject/world/dimensions/minecraft/the_nether/region \
  48 0 16 111 127 79
moddedmc-harness compare-blocks \
  <report-directory>/checkpoint-1/reference/world/dimensions/minecraft/the_nether/region \
  <report-directory>/checkpoint-1/subject/world/dimensions/minecraft/the_nether/region \
  48 0 16 111 127 79
```

Require successful console acknowledgements, identical actual locate
coordinates inside the force-loaded box, the expected portal/processor
geometry and saved-region coverage before interpreting the block receipt.
The separate material witness uses the actual saved non-air block map,
limited to 16 Nether chunks and Y=0..127. It requires at least four
observed obsidian/crying-obsidian frame cells within 12 blocks on each
axis of an observed unconverted stone-brick-family cell. The stock Nether
BlackstoneReplace processor converts these masonry types to blackstone
variants; unrelated terrain or an enabled pack alone is not evidence.
Both saves must have positive frame/masonry evidence. Missing evidence
or unverified data returns 2, differing observed positions or states
(including properties) returns 1, and equality of the observed projection
returns 0. A missing projection entry is *not observed*, not assumed air.
This conservative diagnostic can refuse an actual portal without the
selected masonry, and is not a complete structure geometry or placement
proof. The broader block comparison includes surrounding Nether terrain
and uses the existing sparse air convention; a difference outside the
portal is not by itself a setup or processor defect. No actual custom
portal placement or block-match claim follows from source staging.


### Actual bounded portal comparison

The [single matched-stock run](https://github.com/devmogged/moddedMC-rust/actions/runs/51939221975/job/160586081017)
used product `e865b9cd`, engine `876ed03c`, the existing stock Java 26.3
server cache (SHA-256
`d052f14d7a173734fba553711e5b570162e2f2a313267ee31a21b975a679be64`),
and already installed Temurin 25.0.5.1. Both isolated worlds had exact
copies of the authored pack metadata and structure JSON; neither had a
staged mod archive. Actual seed queries returned 20261120, both enabled
`file/portal-probe`, and both located the ruined portal at `[80, ~, 48]`.
The native enabled list also reported its embedded `pumpkin-unit-test`
pack. The harness reported no execution error, differences or allowances
at the console-assertion stage.

The saved material witness passed: each side had 12 observed
obsidian/crying-obsidian frame cells and three unconverted stone-brick
masonry cells, with **zero differences across all 15 observed positions**.
The wider saved block comparison remained red: **386 differences across
524,288 blocks**. The reported differences include lava/netherrack,
blackstone, gravel, magma, fire and ores. This wider box includes the
portal and surrounding terrain; those differences cannot all be attributed
to either the custom setup or neighboring terrain from this receipt.
Only the specific observed material projection matched. Full portal
geometry, processor behavior and terrain parity remain unverified.
The temporary qualification workflow was removed; no second pair was run.
