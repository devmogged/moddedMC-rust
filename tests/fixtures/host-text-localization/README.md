# Server text localization probe

Build the standalone ABI fixture in your own target directory using the shared build gate:

```powershell
& ..\build.ps1 cargo build --manifest-path tests\fixtures\host-text-localization\Cargo.toml
& tests\fixtures\host-text-localization\pack.ps1 -Library "$env:CARGO_TARGET_DIR\debug\host_text_localization_fixture.dll" -OutDir target\fixtures\host-594\mods
```

Run tests/scenarios/host-text-localization.txt against the matching pack and bot; run tests/client/host-text-localization.txt with the matching pack and --subject-mods target/fixtures/host-594/mods. The probe resolves both vanilla keys and its own shipped language file through the native SDK, checks fallback, empty, invalid and contextual inputs, and sends the actual localized text to the player. The client screenshot must show "Oak Log / Diamond / Oak Log / %!" in the chat HUD.
