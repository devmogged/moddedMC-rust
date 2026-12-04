# Saved chunk snapshot ABI probe (#626)

Build the standalone fixture through the build gate in the worker's own target:

```powershell
& ..\build.ps1 cargo build --manifest-path tests\fixtures\host-saved-chunk-snapshot\Cargo.toml
& tests\fixtures\host-saved-chunk-snapshot\pack.ps1 -Library "$env:CARGO_TARGET_DIR\debug\host_saved_chunk_snapshot_fixture.dll" -OutDir target\fixtures\host-626\mods
```

Run `tests/scenarios/host-saved-chunk-snapshot.txt` with the matching server
and bot, and `tests/client/host-saved-chunk-snapshot.txt` with the matching
server and `--subject-mods target/fixtures/host-626/mods`. The fixture checks
exact canonical state and entity NBT equality between a live chest and its
dormant saved image, including after restart. It distinguishes air from
missing chunks, checks loaded-state before and after the requests, verifies
live changes supersede saved data, and rejects invalid request shapes.
