# Native ON_GROUND placement probe

Build the standalone fixture in the worker's own target using the shared build gate:

```powershell
& ..\build.ps1 cargo build --manifest-path tests\fixtures\host-spawn-placement\Cargo.toml
& tests\fixtures\host-spawn-placement\pack.ps1 -Library "$env:CARGO_TARGET_DIR\debug\host_spawn_placement_fixture.dll" -OutDir target\fixtures\host-616\mods
```

Run `tests/scenarios/host-spawn-placement.txt` with the matching server and bot, and
`tests/client/host-spawn-placement.txt` with the matching server and
`--subject-mods target/fixtures/host-616/mods`. Both create a vanilla block fixture
and invoke the ABI from a loaded-world callback. The probe checks entity-specific
floors, feet/head clearance predicates, fluids, signal sources, a fractional
border, unknown types and an unloaded chunk before and after the query (while
the chunk's position is still inside the default border).
The isolated client's chat HUD should display "Spawn placement PASS".
