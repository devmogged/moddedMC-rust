# Native living-death fixture

The observer distinguishes a direct arrow from its responsible skeleton,
recognizes a source-free death, and returns complete independent item
stacks. The scenario exercises nonlethal and wrong-attacker controls,
invalid batch rejection, the disabled ordinary mob-loot gamerule,
native pickup delay, and restart persistence.

Build from the assigned worktree:

```powershell
& ..\build.ps1 -Command cargo -Rest @('build', '--locked', '--profile', 'pack', '--manifest-path', 'tests/fixtures/host-living-death/Cargo.toml', '-p', 'host-living-death-fixture')
$target = Join-Path 'N:\mmc-target' (Split-Path (Get-Location) -Leaf)
Copy-Item (Join-Path $target 'pack/host_living_death_fixture.dll') target/fixtures/
```

Run `tests/scenarios/host-living-death.txt` on the matching server.
