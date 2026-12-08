# Registered custom statistics and threshold fixture

This synthetic native mod registers three namespaced statistics and a custom
criterion trigger. The server scenario covers the exact threshold crossing,
unrelated statistic IDs, two-player isolation, rejected increments, saturation,
and both players' saved counters after restart. The SDK helper sends each
registered statistic's committed total; Pumpkin evaluates the advancement's
inclusive min/max bounds from that event.

Build the standalone fixture through the assigned worktree's build gate:

~~~powershell
& ..\build.ps1 -Command cargo -Rest @('build', '--locked', '--profile', 'pack', '--manifest-path', 'tests/fixtures/host-criterion-triggers/Cargo.toml', '-p', 'host-criterion-triggers-fixture')
New-Item -ItemType Directory -Force target\fixtures | Out-Null
$target = Join-Path 'N:\mmc-target' (Split-Path (Get-Location) -Leaf)
Copy-Item (Join-Path $target 'pack\host_criterion_triggers_fixture.dll') target\fixtures\
& tests/fixtures/host-criterion-triggers/pack.ps1 -Library target/fixtures/host_criterion_triggers_fixture.dll -OutDir target/fixtures/host-criterion-triggers/mods
~~~

Run tests/scenarios/host-criterion-triggers.txt with the matching server and
bot. Run tests/client/host-custom-statistics.txt with the same server and
--subject-mods target/fixtures/host-criterion-triggers/mods. The client test
uses only synthetic data and inspects the General Statistics screen after a
server restart.
