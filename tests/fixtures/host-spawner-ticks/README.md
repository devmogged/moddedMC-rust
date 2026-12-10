# Ordinary spawner tick fixture

The fixture observes ordinary block spawner ticks and changes a pig target to
a cow through the checked native block-entity API. The server scenario checks
the matching and nonmatching targets, preserved delay/range parameters and
their persisted values after restart.

From the assigned worktree, build through its gate and copy the raw fixture:

```powershell
& ..\build.ps1 -Command cargo -Rest @('build', '--locked', '--config', "profile.pack.inherits='dev'", '--profile', 'pack', '--manifest-path', 'tests/fixtures/host-spawner-ticks/Cargo.toml', '-p', 'host-spawner-ticks-fixture')
New-Item -ItemType Directory -Force target/fixtures | Out-Null
$target = Join-Path 'N:\mmc-target' (Split-Path (Get-Location) -Leaf)
Copy-Item (Join-Path $target 'pack/host_spawner_ticks_fixture.dll') target/fixtures/
```

Run `tests/scenarios/host-spawner-ticks.txt` using the matching integrated
server and a reserved port, following `docs/HARNESS.md`.
