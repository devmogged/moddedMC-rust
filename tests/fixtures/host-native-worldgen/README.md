# Native worldgen heightmap fixture

This fixture exercises the terrain accessors used by native vegetation
features. Its vertical test dimension selects a different biome above Y=0 and
adds a shallow water cap over a solid floor. The callback resolves the live
`MOTION_BLOCKING` height, checks the biome at that Y, reads the frozen
`OCEAN_FLOOR_WG` height, and verifies that all three queries stay inside the
bounded generation region.

Build the fixture through the worktree's build gate, then stage the raw DLL for
the server scenario and package the same library for the real client:

```powershell
& ..\build.ps1 -Command cargo -Rest @('build', '--locked', '--manifest-path', 'tests/fixtures/host-native-worldgen/Cargo.toml', '-p', 'host-native-worldgen-fixture')
New-Item -ItemType Directory -Force target\fixtures | Out-Null
Copy-Item "$env:CARGO_TARGET_DIR\debug\host_native_worldgen_fixture.dll" target\fixtures\
& tests/fixtures/host-native-worldgen/pack.ps1 -Library target/fixtures/host_native_worldgen_fixture.dll -OutDir target/fixtures/host-native-worldgen-mods
```

Run `tests/scenarios/host-native-worldgen.txt` with `-Seed 12345`, a unique run
directory and port, and the matching `pack-dev.exe` and `moddedmc-bot.exe` from
`$env:CARGO_TARGET_DIR\pack`. The client scenario is
`tests/client/host-native-worldgen-heightmap.txt`; run it with the matching
`moddedmc-harness.exe`, the same `pack-dev.exe`, and
`target/fixtures/host-native-worldgen-mods` as `--subject-mods`. Use a separate
reserved port and retain the report under `cache/client-runs/` for screenshot
inspection.
