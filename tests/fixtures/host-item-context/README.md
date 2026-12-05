# Registered item context fixture

The fixture registers an ordinary paper-carrier item with equippable head defaults.
Its GUI/hand model is an emerald icon; its head model is a red cuboid with an
inherited model. Two ordinary items resolve directly to the same models, allowing
the real-client test to compare the selected baked model against distinct controls.
A malformed override falls back to its registered icon.

Build with the worker's existing Cargo target and build gate, then pack the DLL:

```powershell
& ..\build.ps1 cargo build --manifest-path=tests/fixtures/host-item-context/Cargo.toml --offline
& tests/fixtures/host-item-context/pack.ps1 -Library "$env:CARGO_TARGET_DIR\debug\host_item_context_fixture.dll" -OutDir run/host-item-context-mods
```

Run `tests/client/host-item-context.txt` with that subject-mods directory. All
fixture models are synthetic and refer to base-game textures; no game assets are copied.
