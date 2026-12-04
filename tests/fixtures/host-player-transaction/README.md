# Native player transaction fixture

This test-only native mod exercises staged player/block transactions through the
host ABI. The real-client regression in `tests/client/host-player-persistence.txt`
opts into isolated player persistence, uses the ledger with a real selected
hotbar stack, and checks the exact count, custom component, and ledger data
before and after a server restart.

From a Windows worker worktree, set `CARGO_TARGET_DIR` to that worker's existing
target directory, then build and package the fixture (debug only):

```powershell
& ..\build.ps1 cargo build --locked --manifest-path tests/fixtures/host-player-transaction/Cargo.toml -p host-player-transaction-fixture
& tests/fixtures/host-player-transaction/pack.ps1 -Library "$env:CARGO_TARGET_DIR\debug\host_player_transaction_fixture.dll" -OutDir target/fixtures/host-player-transaction/mods
```

Use the worker's matching `moddedmc-harness.exe client` and `pack-dev.exe` with
the scenario and `--subject-mods target/fixtures/host-player-transaction/mods`.
Run on the worker's reserved isolated server port. The fixture is not a
production mod.
