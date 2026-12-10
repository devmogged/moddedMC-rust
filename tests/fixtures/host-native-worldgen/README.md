# Native worldgen heightmap fixture

This fixture exercises the terrain accessors used by native vegetation
features. Its heightmap probe runs at `VegetalDecoration`, the same feature
step used by Farmer's Delight's wild crops. The vertical test dimension selects
a different biome above Y=0 and adds a shallow water cap over a solid floor.
The callback compares the frozen world-surface height with the live
`MOTION_BLOCKING` height, checks the biome at that resolved Y, reads the frozen
`OCEAN_FLOOR_WG` height, and verifies that every query stays inside the bounded
generation region.

The same fixture admits a custom biome through a datapack tag and samples
unloaded source columns with the bounded noise-biome query. A configured
feature checks exact block and fluid states for dry, source, flowing,
falling, lava and waterlogged cells before writing its marker.

The final decoration callback also installs a chest with an explicit loot
table and a blaze spawner using `moddedmc:worldgen_block_entities`. It rejects
invalid payloads, stale states, non-entity blocks, out-of-radius placement and
replacement of an existing block entity. The console scenario compares the
loaded spawner's exact target, changes it to a zombie, and checks both entities
again after restart. The real-client scenario
`tests/client/host-native-worldgen-block-entities.txt` captures the generated,
updated and restored spawner.

Build the fixture through the worktree's build gate, then stage the raw DLL for
the server scenario and package the same library for the real client:

```powershell
& ..\build.ps1 -Command cargo -Rest @('build', '--locked', '--config', "profile.pack.inherits='dev'", '--profile', 'pack', '--manifest-path', 'tests/fixtures/host-native-worldgen/Cargo.toml', '-p', 'host-native-worldgen-fixture')
New-Item -ItemType Directory -Force target\fixtures | Out-Null
$target = Join-Path 'N:\mmc-target' (Split-Path (Get-Location) -Leaf)
Copy-Item (Join-Path $target 'pack\host_native_worldgen_fixture.dll') target\fixtures\
& tests/fixtures/host-native-worldgen/pack.ps1 -Library target/fixtures/host_native_worldgen_fixture.dll -OutDir target/fixtures/host-native-worldgen-mods
```

Run `tests/scenarios/host-native-worldgen.txt` with `-Seed 12345`, a unique run
directory and port, and the matching `pack-dev.exe` and `moddedmc-bot.exe` from
`$target\pack`. The client scenario is
`tests/client/host-native-worldgen-heightmap.txt`; run it with the matching
`moddedmc-harness.exe`, the same `pack-dev.exe`, and
`target/fixtures/host-native-worldgen-mods` as `--subject-mods`. Use a separate
reserved port and retain the report under `cache/client-runs/` for screenshot
inspection.
