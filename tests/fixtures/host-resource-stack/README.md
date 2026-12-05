# Ordered resource stack fixture

Build the standalone probe with the worker's own target directory and build gate:

```powershell
& ..\build.ps1 cargo build --locked --manifest-path tests\fixtures\host-resource-stack\Cargo.toml
New-Item -ItemType Directory -Force target\fixtures | Out-Null
Copy-Item "$env:CARGO_TARGET_DIR\debug\host_resource_stack_fixture.dll" target\fixtures\
& tests\fixtures\host-resource-stack\pack.ps1 -Library target\fixtures\host_resource_stack_fixture.dll -OutDir target\fixtures\host-resource-stack-mods
```

The server scenario stages two world datapacks with the same resource ID. It
checks the exact loader IDs and unmerged bytes, legacy highest-priority reads
and deduplicated listing, stale generation rejection after enable, disable and
reload, reversed precedence, absent resources and invalid paths. The client
scenario stages the same files in a disposable world and invokes the probe
through the connected 26.3 client's chat input before and after enabling the
higher-priority pack. Use the packaged fixture directory as `--subject-mods`.
The capability has no custom visual rendering.
