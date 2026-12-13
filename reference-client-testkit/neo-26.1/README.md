# Epic Knights reference client

This Windows harness adapter runs the original 10.18 release on NeoForge 26.1.2. It is a test dependency. The deployed client uses Fabric 26.3 and the companion. The two clients run separately with offline test users, fresh game directories and the harness's machine-wide graphical slot.

Use JDK 25 and the [locally prepared Epic Knights package](../../mods/epic-knights/README.md). Build `moddedmc-harness`, `moddedmc-bot` and `pack-dev` in the engine workspace with the pack profile. Run these commands in the repository root, choosing unused ports for each run.

```powershell
$adapter = 'reference-client-testkit/neo-26.1'
$harness = 'engine/target/pack/moddedmc-harness.exe'
$reference = 'cache/ek-reference'
python -B "$adapter/prepare-epic-knights.py" $env:EPIC_KNIGHTS_RELEASE_JAR
if ($LASTEXITCODE) { throw 'Reference preparation failed' }
& $harness client "$reference/tests/epic-knights-equipment-presentation.txt" --subject "oracle:$reference/oracle.json" --client-launcher "$adapter/epic-knights.ps1" --run-root "$reference/equipment" --port 39700 --startup-timeout-ms 240000 --json > "$reference/equipment.json"
if ($LASTEXITCODE) { throw 'Inspect the original equipment report' }
python -B "$adapter/catalog-epic-knights.py" "$reference/equipment.json"
if ($LASTEXITCODE) { throw 'Original catalog is incomplete' }
```

Preparation verifies the local mod, downloads the pinned dependencies and NeoForge installer, checks their hashes and builds the adapter. It translates the checked-in scenes into `cache/ek-reference/tests`. The original uses its native attachment and lance components. Companion-only pack and carrier assertions stay on the Fabric side. The original diagnostics must match the known release warnings exactly. The Fabric checks require a clean render log.

Use a fresh directory containing only the prepared Epic Knights package. The Creative checks depend on its position within the Server Mods tab.

```powershell
$run = Join-Path $reference ([guid]::NewGuid().ToString('N'))
New-Item -ItemType Directory -Path "$run/mods" | Out-Null
Copy-Item -LiteralPath target/mods/epic-knights.mmc -Destination "$run/mods"
$server = 'engine/target/pack/pack-dev.exe'
& $harness run "$reference/tests/epic-knights-registry.txt" --reference "oracle:$reference/oracle.json" --subject $server --subject-mods "$run/mods" --run-root "$run/registry" --keep --json > "$run/registry.json"
if ($LASTEXITCODE) { throw 'Inspect the registry comparison' }
& $harness client "$reference/tests/epic-knights-original-inventory.txt" --subject "oracle:$reference/oracle.json" --client-launcher "$adapter/epic-knights.ps1" --run-root "$run/original" --port 39702 --startup-timeout-ms 240000 --json > "$run/original.json"
if ($LASTEXITCODE) { throw 'Inspect the original inventory report' }
& $harness client "$reference/tests/epic-knights-inventory.txt" --subject $server --subject-mods "$run/mods" --run-root "$run/fabric" --port 39704 --json > "$run/fabric.json"
if ($LASTEXITCODE) { throw 'Inspect the Fabric inventory report' }
& $harness client tests/client/epic-knights-creative.txt --subject $server --subject-mods "$run/mods" --run-root "$run/creative" --port 39706 --json > "$run/creative.json"
if ($LASTEXITCODE) { throw 'Inspect the Fabric Creative report' }
python -B "$adapter/catalog-epic-knights.py" "$reference/equipment.json" --creative-report "$run/creative.json" --compare-icons "$run/original" "$run/fabric"
```

The registry comparison checks stored IDs on both servers. Each Fabric inventory page checks names, translation keys, model IDs, stack limits, durability, repair tags and the full default tooltip. The hidden cat-ears item has an explicit name fallback. The Creative comparison checks all 459 visible models in order.

Run the generated `shield-response`, `pavise-presentation` and `ranged-presentation` scenes to check playback in both clients. The reference adapter listens to played sounds and supports `assert_sound` with a sound ID and optional `since_tick`. The shield scene also checks the original offhand stack and health after four hits while holding the use key.

The optional `--compare-icons` measurement uses Pillow and compares 32 × 32 pixel slot interiors across 13 pages at GUI scale 2. It reports every difference for inspection. It does not certify held, placed or worn models. Run the corresponding scenes on both clients and inspect the captures under each run's `client/screenshots` directory. Keep the reports, screenshots, server installation and mod files under the ignored cache.
