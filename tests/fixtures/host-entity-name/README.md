# Native entity display name fixture (#582)

Build the standalone SDK consumer through the worker's isolated build gate, then copy the debug library into the scenario fixture directory and package it for the real client:

```powershell
& ..\build.ps1 cargo build --manifest-path tests\fixtures\host-entity-name\Cargo.toml
New-Item -ItemType Directory -Force target\fixtures | Out-Null
Copy-Item "$env:CARGO_TARGET_DIR\debug\host_entity_name_fixture.dll" target\fixtures\
& tests\fixtures\host-entity-name\pack.ps1 -Library target\fixtures\host_entity_name_fixture.dll -OutDir cache\582-mods
```

Run `tests/scenarios/host-entity-name.txt` with the matching server/bot and `tests/client/host-entity-name.txt` with `--subject-mods cache/582-mods`. The probe reads the real command sender and two native pigs (default and named), renames the named pig to a styled UTF-8 component, checks the previous owned string and the new flattened value, then checks persistence after a restart. The client also observes the native pig renderer and screenshots of its visible name.
