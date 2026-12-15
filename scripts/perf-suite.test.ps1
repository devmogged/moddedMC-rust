# Exercise the real runner and log readers, replacing only the server launch with a fixed transcript.
$ErrorActionPreference = 'Stop'
$root = Split-Path $PSScriptRoot -Parent
$fixture = Join-Path $root "target/perf-test-$([Guid]::NewGuid())"
$dir = (New-Item -ItemType Directory -Path "$fixture/scripts" -Force).FullName
Add-Type -AssemblyName System.IO.Compression.FileSystem
function Write-TestArchive($name, $entry, $json) {
    $zip = [IO.Compression.ZipFile]::Open("$fixture/$name", 'Create')
    try {
        $writer = [IO.StreamWriter]::new($zip.CreateEntry($entry).Open())
        try { $writer.Write($json) } finally { $writer.Dispose() }
    } finally { $zip.Dispose() }
}

try {
    Copy-Item "$PSScriptRoot/perf.ps1", "$PSScriptRoot/perf-suite.ps1" -Destination $dir
    New-Item -ItemType Directory -Path "$fixture/tests/bench", "$fixture/mods" -Force | Out-Null
    Set-Content "$fixture/tests/bench/perf-boot.txt" 'start'
    Write-TestArchive 'mods/create.mmc' 'mod.json' '{"id":"create"}'
    Write-TestArchive 'mods/addon.mmc' 'mod.json' '{"id":"addon","dependencies":["create"]}'
    Write-TestArchive 'server.jar' 'version.json' '{"id":"26.3"}'
    $sha = 'f' * 40
    @{ main = $sha; commit = 'e' * 40; merges = @(1..10 | ForEach-Object {
        @{ pr = $_; commit = $_.ToString('x40') }
    }) } | ConvertTo-Json -Depth 4 | Set-Content "$fixture/ref.json"
    @'
param([string]$RunDir, [switch]$Vanilla, [string]$ModsDirectory, [int]$Port)
$directory = Join-Path (Split-Path $PSScriptRoot -Parent) $RunDir
New-Item -ItemType Directory -Path "$directory/world", "$directory/mods" -Force | Out-Null
Set-Content "$directory/world/level.dat" 'test'
if ($ModsDirectory) { Copy-Item "$ModsDirectory/*.mmc" "$directory/mods" }
$lines = @('The game time is 10 ticks', '[perf] window start')
if ($Vanilla) {
    $lines += 'Average time per tick: 1.25ms (Target: 50.0ms)'
    $lines += 'Percentiles: P50: 1.1ms P95: 2.1ms P99: 6.5ms. Sample: 100'
} else {
    $lines += 'tick-stats ticks=100 mean_ms=99 p50_ms=1 p95_ms=2 p99_ms=3 max_ms=4'
    $lines += 'tick-stats ticks=100 mean_ms=2 p50_ms=1 p95_ms=2 p99_ms=3 max_ms=4'
    $count = @(Get-ChildItem "$directory/mods" -Filter '*.mmc').Count
    if ($Port -eq 30010) { $lines += 'moddedmc: addon failed to register (code 1)'; $count-- }
    $lines += "moddedmc: loaded $count mods in 1s"
}
$lines += '[perf] window end', 'The game time is 210 ticks'
$lines | Set-Content "$directory/scenario.log"
@('{"event":"ready","seconds":1}', '{"event":"ready","seconds":0.5}',
  '{"event":"memory","rss_bytes":1000,"private_bytes":900,"peak_rss_bytes":1200}',
  '{"event":"window_end","seconds":10,"cpu_seconds":0.2}') | Set-Content "$directory/measurements.jsonl"
'@ | Set-Content "$dir/scenario.ps1"
    $exe = "$fixture/server.jar"
    $params = @{
        Server = $exe; BotExe = $exe; ServerCommit = $sha; ModsDirectory = "$fixture/mods"
        Out = "$fixture/results.json"; Reference = "$fixture/ref.json"; PreviousServer = $exe
        PreviousModsDirectory = "$fixture/mods"; JavaExe = $exe; VanillaJar = $exe
        Only = @('none/perf-boot', 'mod/addon/perf-boot'); PortBase = 30000; IndividualMods = $true
    }
    & "$dir/perf-suite.ps1" @params
    $data = Get-Content "$fixture/results.json" -Raw | ConvertFrom-Json
    $rows = $data.results
    if ($rows.Count -ne 5 -or ($rows.subject -join ',') -ne 'java,main,previous,main,previous') { throw 'wrong comparison matrix' }
    if ($rows[0].metrics.tick_mean_ms -ne 1.25 -or $rows[0].metrics.tick_p99_ms -ne 6.5) { throw 'wrong Java statistics' }
    if ($rows[1].metrics.tick_mean_ms -ne 2 -or $rows[2].metrics.tps -ne 20) { throw 'wrong Rust statistics' }
    if ($rows[3].metrics.boot_restart_s -ne 0.5 -or ($rows[3].mods -join ',') -ne 'addon,create') { throw 'missing dependency' }
    if ($rows[4].ok -or $rows[4].metrics -or $rows[4].error -notmatch 'Registration failed for addon') { throw 'accepted incomplete pack' }
    Write-Host 'Performance comparison runner passed'
} finally {
    if ((Split-Path $dir -Parent) -eq $fixture -and (Split-Path $fixture -Leaf) -like 'perf-test-*') {
        Remove-Item -LiteralPath $fixture -Recurse -Force
    }
}
