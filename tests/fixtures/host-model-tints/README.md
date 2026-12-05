# Position tint fixture

Build this standalone fixture with the shared build gate and the worker's existing `CARGO_TARGET_DIR`:

```powershell
& ..\build.ps1 cargo build --manifest-path tests\fixtures\host-model-tints\Cargo.toml
& tests\fixtures\host-model-tints\pack.ps1 -Library "$env:CARGO_TARGET_DIR\debug\host_model_tints_fixture.dll" -OutDir target\fixtures\host-304\mods
```

Run `tests/client/host-position-tints.txt` through the real-client harness using the matching server and `--subject-mods target/fixtures/host-304/mods`. The fixture has two distinct tint definitions sharing one geometry. It asserts adjacent block colors, a held item's target-derived color, and stability after restart. The expected values come from the released reference color calculation. No reference mod or Minecraft game files are included in this fixture.
