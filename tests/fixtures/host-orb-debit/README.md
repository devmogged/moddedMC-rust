# Guarded experience orb debit fixture (#548)

Build this standalone SDK consumer through the worker's build gate with an isolated target:

```powershell
& ..\build.ps1 cargo build --manifest-path tests\fixtures\host-orb-debit\Cargo.toml
New-Item -ItemType Directory -Force target\fixtures | Out-Null
Copy-Item "$env:CARGO_TARGET_DIR\debug\host_orb_debit_fixture.dll" target\fixtures\
& tests\fixtures\host-orb-debit\pack.ps1 -Library target\fixtures\host_orb_debit_fixture.dll -OutDir target\fixtures\host-548\mods
```

Run `tests/scenarios/host-orb-debit.txt` with the matching server/bot and `tests/client/host-orb-debit.txt` with `--subject-mods target/fixtures/host-548/mods`. The probe checks invalid and stale snapshots, partial debit of a single orb and a stacked orb, exact conservation across a save/restart, full removal, and ordinary player pickup of the remaining four XP. The client additionally observes native orb renderers and screenshots. The host library regression separately exercises the new operations during spawn grace and validates malformed snapshot totals.
