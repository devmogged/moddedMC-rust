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
    $tokens = $null
    $parseErrors = $null
    foreach ($script in 'perf.ps1', 'perf-suite.ps1') {
        $null = [Management.Automation.Language.Parser]::ParseFile("$dir/$script", [ref]$tokens, [ref]$parseErrors)
        if ($parseErrors.Count) { throw "$script has parse errors: $parseErrors" }
    }
    New-Item -ItemType Directory -Path "$fixture/tests/bench", "$fixture/mods" -Force | Out-Null
    Set-Content "$fixture/tests/bench/perf-boot.txt" 'start'
    New-Item -ItemType Directory -Path "$fixture/tests/bench/suite" | Out-Null
    Set-Content "$fixture/tests/bench/suite/explore-5.txt" 'start'
    Write-TestArchive 'mods/create.mmc' 'mod.json' '{"id":"create"}'
    Write-TestArchive 'mods/addon.mmc' 'mod.json' '{"id":"addon","dependencies":["create"]}'
    Write-TestArchive 'mods/createaddition.mmc' 'mod.json' '{"id":"createaddition"}'
    Write-TestArchive 'server.jar' 'version.json' '{"id":"26.4.1"}'
    $sha = 'f' * 40
    @{ main = $sha; commit = 'e' * 40; merges = @(1..10 | ForEach-Object {
        @{ pr = $_; commit = $_.ToString('x40') }
    }) } | ConvertTo-Json -Depth 4 | Set-Content "$fixture/ref.json"
    @'
param([string]$RunDir, [switch]$Vanilla, [string]$ModsDirectory, [int]$Port,
      [switch]$PackagedAssetsOnly, [int]$RequiredMmcCount, [switch]$Fresh,
      [string]$Scenario, [long]$Seed)
$directory = Join-Path (Split-Path $PSScriptRoot -Parent) $RunDir
if ($PackagedAssetsOnly -and ($Vanilla -or $Fresh -or (Test-Path -LiteralPath $directory) -or $RequiredMmcCount -ne 3)) {
    throw 'Mock packaged-only mode requires an absent directory and exact declared native packages'
}
New-Item -ItemType Directory -Path "$directory/world", "$directory/mods" -Force | Out-Null
New-Item -ItemType Directory -Path "$directory/world/region", "$directory/world/entities" -Force | Out-Null
Set-Content "$directory/world/level.dat" 'test'
if ($ModsDirectory) { Copy-Item "$ModsDirectory/*.mmc" "$directory/mods" }
$lines = @('The game time is 10 ticks', '[perf] window start')
if ($Vanilla) {
    $header = [byte[]]::new(16384)
    $header[2] = 2; $header[3] = 1; $header[4094] = 3; $header[4095] = 1
    [IO.File]::WriteAllBytes("$directory/world/region/r.0.0.mca", $header)
    [IO.File]::WriteAllBytes("$directory/world/entities/r.0.0.mca", $header)
    $lines += 'Average time per tick: 1.25ms (Target: 50.0ms)'
    $lines += 'Percentiles: P50: 1.1ms P95: 2.1ms P99: 6.5ms. Sample: 100'
} else {
    $header = [byte[]]::new(160)
    [Text.Encoding]::ASCII.GetBytes('PUMP').CopyTo($header, 0)
    $header[7] = 3; $header[32] = 3; $header[159] = 128
    if ($env:MODDEDMC_TICK_STATS -ne '1') {
        [IO.File]::WriteAllBytes("$directory/world/region/r.0.0.pump", $header)
    }
    if ($env:MODDEDMC_TICK_STATS -eq '1') {
        $ticks = if ($Port -eq 30002) { @(9999) + (1..201) } else { 9999, 10, 30, 20 }
        foreach ($ms in $ticks) {
            $lines += "tick-stats ticks=1 mean_ms=$ms p50_ms=$ms p95_ms=$ms p99_ms=$ms max_ms=$ms"
        }
    } else {
        $lines += 'tick-stats ticks=100 mean_ms=99 p50_ms=1 p95_ms=2 p99_ms=3 max_ms=4'
        $lines += 'tick-stats ticks=100 mean_ms=2 p50_ms=1 p95_ms=2 p99_ms=3 max_ms=4'
    }
    $count = @(Get-ChildItem "$directory/mods" -Filter '*.mmc').Count
    $fullBoot = !$PackagedAssetsOnly -and $count -eq 3 -and (Split-Path $Scenario -Leaf) -eq 'perf-boot.txt'
    if ($Port -eq 30022) { $lines += 'moddedmc: addon failed to register (code 1)'; $count-- }
    $lines += "moddedmc: loaded $count mods in 1s"
    if ($Port -ne 31002) {
        if ($Port -eq 31008) { $count = 0 }
        $lines += "moddedmc: loaded $count mods in 1s"
    }
    $overflow = 'WARN moddedmc: 42 custom block states exceed the stock carrier pool and are drawn with display entities'
    if ($Port -eq 32002) { $lines += "10:42:00.003  $overflow", $overflow }
    if ($Port -eq 32004) { $lines += "[bot] $overflow", "10:42:00 $overflow (quoted)" }
    $displayExhausted = 'WARN moddedmc: stock block display carriers exhausted'
    if ($Port -eq 33002) { $lines += "10:42:00.003  $displayExhausted", $displayExhausted }
    if ($Port -eq 33004) {
        $lines += "[bot] $displayExhausted", "10:42:00 $displayExhausted (quoted)",
            '10:42:00 INFO moddedmc: stock block display carriers exhausted',
            '10:42:00 WARN moddedmc: stock block display carriers exhausted elsewhere'
    }
    if ($Port -eq 34002) { $lines += $overflow, $displayExhausted }
    if ($fullBoot) {
        # A real perf-boot has two start/stop pairs; use the wrapper's actual seed.
        $lines += "10:42:00  WARN No level.dat in world, creating a new world with seed $Seed",
            '  WARN Pumpkin is currently under heavy development!  ',
            '10:42:00 WARN The input is not a TTY; falling back to simple logger and ignoring `use_tty` setting'
        if ($Port -eq 36002) {
            $lines += '10:42:00 WARN unknown startup warning', '  ERROR unknown startup error  ',
                '10:42:01.123 FATAL unknown startup fatal'
        }
        if ($Port -eq 36004) {
            $lines += '  [bot] WARN quoted', '10:42:00 INFO quoted ERROR', '[test] FATAL quoted',
                'INFO WARN not a native severity'
        }
        if ($Port -eq 38004) {
            $lines += "WARN No level.dat in world, creating a new world with seed $($Seed + 1)"
        }
        $lines += '[scenario] normal-stop exit-code=0',
            'WARN Pumpkin is currently under heavy development!',
            'ERROR Failed to fetch Bedrock OIDC keys: Public key build failed: error sending request for url (https://client.discovery.minecraft-services.net/api/v1.0/discovery/MinecraftPE/builds/1.0.0.0)'
        if ($Port -eq 37002) { $lines += "WARN No level.dat in world, creating a new world with seed $Seed" }
        if ($Port -eq 39006) { $lines += 'ERROR unknown second-pair diagnostic' }
        if ($Port -eq 38002) { $lines += '[scenario] normal-stop exit-code=1' }
        elseif ($Port -ne 37004) { $lines += '[scenario] normal-stop exit-code=0' }
        if ($Port -eq 40002) { $lines += @(1..10 | ForEach-Object { "WARN late diagnostic $_" }) }
    } else {
        $lines += '10:42:00 WARN late tick', '10:42:00 ERROR invalid structure', '[bot] disconnected (os error 10053)'
    }
}
$lines += '[perf] window end', 'The game time is 210 ticks', '[probe] items=8750', '[probe] xp_orbs=0'
if ($PackagedAssetsOnly) {
    $packageLines = @(Get-ChildItem -LiteralPath "$directory/mods" -File -Filter '*.mmc' | Sort-Object Name | ForEach-Object {
        "[mods] SHA256 $((Get-FileHash -LiteralPath $_.FullName).Hash) $($_.Name)"
    })
    $second = @($packageLines.Clone())
    switch ($Port) {
        35012 { $second[0] = $second[0] -replace '[A-F0-9]{64}', ('0' * 64) }
        35014 { $second += $second[0] }
        35016 { $second = $second[1..2] }
    }
    $lines = $packageLines + @('[scenario] packaged-assets-only=1 boot=1', 'Started server; took 1s',
        '[scenario] normal-stop exit-code=0') + $second + @('[scenario] packaged-assets-only=1 boot=2',
        'Started server; took 0s', '[scenario] normal-stop exit-code=0') + $lines
    if ($Port -eq 35010) {
        # The log claims another complete native boot but benchmark sampling
        # has only its original two ready events.
        $lines += $packageLines + @('[scenario] packaged-assets-only=1 boot=3',
            'Started server; took 0s', '[scenario] normal-stop exit-code=0')
    }
}
$lines | Set-Content "$directory/scenario.log"
if ($PackagedAssetsOnly -and $Port -eq 35018) {
    [IO.File]::AppendAllText("$directory/mods/create.mmc", 'synthetic changed archive')
}
@('{"event":"ready","seconds":1}', '{"event":"ready","seconds":0.5}',
  '{"event":"memory","rss_bytes":1000,"private_bytes":900,"peak_rss_bytes":1200}',
  '{"event":"window_end","seconds":10,"cpu_seconds":0.2}') | Set-Content "$directory/measurements.jsonl"
if ($PackagedAssetsOnly -and $Port -ne 35004) {
    $hash = (Get-FileHash -LiteralPath "$directory/scenario.log").Hash
    if ($Port -eq 35006) { $hash = '0' * 64 }
    $boots = if ($Port -eq 35010) { 3 } else { 2 }
    $receipt = "[scenario] packaged-assets-only: $boots complete normal boots, 0 local asset JAR admission/failure lines, log SHA256=$hash"
    Write-Host $receipt
    if ($Port -eq 35008) { Write-Host $receipt }
}
'@ | Set-Content "$dir/scenario.ps1"
    $exe = "$fixture/server.jar"
    $params = @{
        Server = $exe; BotExe = $exe; ServerCommit = $sha; ModsDirectory = "$fixture/mods"
        Out = "$fixture/results.json"; Reference = "$fixture/ref.json"; PreviousServer = $exe
        PreviousModsDirectory = "$fixture/mods"; JavaExe = $exe; VanillaJar = $exe
        Only = @('none/perf-boot', 'mod/*/perf-boot'); PortBase = 30000; IndividualMods = $true; BootPairs = 3
    }
    & "$dir/perf-suite.ps1" @params
    $data = Get-Content "$fixture/results.json" -Raw | ConvertFrom-Json
    $rows = $data.results
    if ($rows.Count -ne 7 -or ($rows.subject -join ',') -ne 'java,main,previous,main,previous,main,previous') { throw 'wrong comparison matrix' }
    if ($rows[0].repeats.Count -ne 2 -or $rows[2].repeats[1].boot_restart_s -ne 0.5 -or $rows[3].repeats) {
        throw 'wrong startup trial counts'
    }
    if ($data.archives.main.create -ne (Get-FileHash "$fixture/mods/create.mmc").Hash -or
        $data.archives.previous.addon -ne (Get-FileHash "$fixture/mods/addon.mmc").Hash) { throw 'wrong archive hashes' }
    if ($rows[0].metrics.tick_mean_ms -ne 1.25 -or $rows[0].metrics.tick_p99_ms -ne 6.5) { throw 'wrong Java statistics' }
    if ($rows[1].metrics.tick_mean_ms -ne 2 -or $rows[2].metrics.tps -ne 20) { throw 'wrong Rust statistics' }
    if ($rows[3].metrics.boot_restart_s -ne 0.5 -or ($rows[3].mods -join ',') -ne 'addon,create') { throw 'missing dependency' }
    if ($rows[4].ok -or $rows[4].metrics -or $rows[4].error -notmatch 'Registration failed for addon') { throw 'accepted incomplete pack' }
    if (($rows[5].mods -join ',') -ne 'createaddition,create' -or !$rows[6].ok) { throw 'missing Create interface provider' }
    if ($rows[1].metrics.cpu_seconds -ne 0.2 -or $rows[1].metrics.cpu_pct_of_core -ne 2) { throw 'wrong CPU units' }
    if ($rows[1].metrics.warn_lines -ne 1 -or $rows[1].metrics.error_lines -ne 1) { throw 'wrong log level counts' }
    if ($rows[0].metrics.end_items -ne 8750 -or $rows[0].metrics.end_xp_orbs -ne 0) { throw 'wrong end counts' }
    if ($rows[0].metrics.stored_chunks -ne 2 -or $rows[0].metrics.bytes_per_chunk -ne 8192 -or
        $rows[1].metrics.stored_chunks -ne 3) { throw 'wrong terrain chunk count or bytes' }
    $params.Only = @('full/suite/explore-5')
    & "$dir/perf-suite.ps1" @params
    $rows = (Get-Content "$fixture/results.json" -Raw | ConvertFrom-Json).results
    if ($rows.Count -ne 2 -or $rows[0].metrics.timed_ticks -ne 200 -or $rows[0].metrics.tick_mean_ms -ne 100.5 -or
        $rows[0].metrics.tick_p99_ms -ne 150 -or $rows[0].metrics.tick_max_ms -ne 200) { throw 'wrong full windows' }
    if ($rows[1].metrics.timed_ticks -ne 3 -or $rows[1].metrics.tick_mean_ms -ne 20 -or
        $rows[1].metrics.tick_p50_ms -ne 20 -or $rows[1].metrics.tick_p99_ms -ne 30) { throw 'wrong short sample' }
    if ($null -eq $rows[0].metrics.stored_chunks -or $rows[0].metrics.stored_chunks -ne 0 -or
        $null -ne $rows[0].metrics.bytes_per_chunk) { throw 'empty world should have zero chunks and no per-chunk size' }
    $params.Only = @('full/perf-boot')
    $params.PortBase = 31000
    & "$dir/perf-suite.ps1" @params
    $rows = (Get-Content "$fixture/results.json" -Raw | ConvertFrom-Json).results
    if ($rows.Count -ne 2 -or @($rows | Where-Object { $_.ok -or $_.metrics -or $_.repeats -or
            $_.error -notmatch 'Expected every staged mod' }).Count) { throw 'accepted missing or zero load report' }
    $params.PortBase = 32000
    $params.BootPairs = 1
    & "$dir/perf-suite.ps1" @params
    $rows = (Get-Content "$fixture/results.json" -Raw | ConvertFrom-Json).results
    if ($rows.Count -ne 2 -or $rows[0].subject -ne 'main' -or $rows[0].ok -or $rows[0].metrics -or
        $rows[0].carrier_overflow_warnings -ne 2 -or $rows[0].error -cne 'Full pack exceeded the stock carrier pool') {
        throw 'full boot accepted exact carrier overflow warnings'
    }
    if ($rows[1].subject -ne 'previous' -or $rows[1].ok -or $rows[1].carrier_overflow_warnings -or
        $rows[1].boot_diagnostics[0].unexpected -ne 1 -or $rows[1].error -cne 'Full pack boot has unexpected server diagnostics') {
        throw 'exact carrier overflow guard must distinguish a real unexpected WARN suffix from an exhaustion receipt'
    }
    $params.PortBase = 33000
    & "$dir/perf-suite.ps1" @params
    $rows = (Get-Content "$fixture/results.json" -Raw | ConvertFrom-Json).results
    if ($rows.Count -ne 2 -or $rows[0].subject -ne 'main' -or $rows[0].ok -or $rows[0].metrics -or
        $rows[0].display_carrier_exhaustion_warnings -ne 2 -or $rows[0].carrier_overflow_warnings -or
        $rows[0].error -cne 'Full pack exhausted the stock block display carriers') {
        throw 'full boot accepted exact stock block display carrier exhaustion warnings'
    }
    if ($rows[1].subject -ne 'previous' -or $rows[1].ok -or $rows[1].display_carrier_exhaustion_warnings -or
        $rows[1].boot_diagnostics[0].unexpected -ne 2 -or $rows[1].error -cne 'Full pack boot has unexpected server diagnostics') {
        throw 'display exhaustion count must not claim generic WARN suffixes'
    }
    $params.PortBase = 34000
    & "$dir/perf-suite.ps1" @params
    $rows = (Get-Content "$fixture/results.json" -Raw | ConvertFrom-Json).results
    if ($rows.Count -ne 2 -or $rows[0].ok -or $rows[0].metrics -or
        $rows[0].carrier_overflow_warnings -ne 1 -or $rows[0].display_carrier_exhaustion_warnings -ne 1 -or
        $rows[0].error -cne 'Full pack exceeded the stock carrier pool' -or !$rows[1].ok) {
        throw 'full boot lost one of two exact exhaustion warnings or changed its existing rejection'
    }
    # Only the exact reviewed engine notices (including the first creation seed)
    # are admitted. INFO/message/bot lookalikes are not native diagnostics.
    $params.PortBase = 36000
    & "$dir/perf-suite.ps1" @params
    $rows = (Get-Content "$fixture/results.json" -Raw | ConvertFrom-Json).results
    $rejected = $rows[0].boot_diagnostics[0]
    $accepted = $rows[1].boot_diagnostics[0]
    if ($rows.Count -ne 2 -or $rows[0].ok -or $rows[0].metrics -or
        $rows[0].error -cne 'Full pack boot has unexpected server diagnostics' -or
        $rejected.unexpected -ne 3 -or ($rejected.first_diagnostics.level -join ',') -cne 'WARN,ERROR,FATAL' -or
        @($rejected.first_diagnostics | Where-Object { $_.line -lt 1 -or $_.after_normal_stops -ne 0 -or $_.message }).Count -or
        $rejected.allowed -ne 5 -or $rejected.normal_stops -ne 2 -or $rejected.measured_ready -ne 2 -or
        !$rows[1].ok -or $accepted.unexpected -ne 0 -or $accepted.allowed -ne 5 -or
        $accepted.normal_stops -ne 2 -or $accepted.measured_ready -ne 2 -or !$accepted.seed_present) {
        throw 'full boot accepted unexpected diagnostics or rejected exact reviewed positive controls'
    }
    # Bind the diagnostic summary to the actual retained synthetic raw log.
    $runs = @(Get-ChildItem -LiteralPath "$fixture/run/perf" -Directory | ForEach-Object {
        $summary = Join-Path $_.FullName 'summary.json'
        if (Test-Path -LiteralPath $summary) {
            $inputPort = (Get-Content -LiteralPath $summary -Raw | ConvertFrom-Json).inputs.port
            if ($inputPort -in 36002, 36004) { @{ port = $inputPort; path = $_.FullName } }
        }
    })
    $failedRun = @($runs | Where-Object { $_.port -eq 36002 })
    $passedRun = @($runs | Where-Object { $_.port -eq 36004 })
    if ($failedRun.Count -ne 1 -or $passedRun.Count -ne 1) { throw 'missing trial-specific diagnostic logs' }
    $failLog = Join-Path $failedRun[0].path 'scenario.log'
    $passLog = Join-Path $passedRun[0].path 'scenario.log'
    $rawFailureLines = @(Get-Content -LiteralPath $failLog)
    if ($rejected.log_sha256 -cne (Get-FileHash -LiteralPath $failLog).Hash.ToLowerInvariant() -or
        $accepted.log_sha256 -cne (Get-FileHash -LiteralPath $passLog).Hash.ToLowerInvariant() -or
        $rawFailureLines[$rejected.first_diagnostics[0].line - 1] -cne '10:42:00 WARN unknown startup warning' -or
        !(Test-Path -LiteralPath (Join-Path $failedRun[0].path 'world/level.dat')) -or
        (Test-Path -LiteralPath (Join-Path $passedRun[0].path 'world'))) {
        throw 'diagnostic receipt lost exact log or changed failed/successful run retention'
    }
    $params.PortBase = 37000
    & "$dir/perf-suite.ps1" @params
    $rows = (Get-Content "$fixture/results.json" -Raw | ConvertFrom-Json).results
    if ($rows.Count -ne 2 -or $rows[0].ok -or $rows[0].boot_diagnostics[0].unexpected -ne 1 -or
        $rows[0].boot_diagnostics[0].first_diagnostics[0].after_normal_stops -ne 1 -or
        $rows[0].error -cne 'Full pack boot has unexpected server diagnostics' -or
        $rows[1].ok -or $rows[1].boot_diagnostics[0].normal_stops -ne 1 -or
        $rows[1].error -cne 'Full pack boot lacks two measured starts, two valid normal stops or an exact seed') {
        throw 'accepted a second fresh-world warning or missing normal stop'
    }
    $params.PortBase = 38000
    & "$dir/perf-suite.ps1" @params
    $rows = (Get-Content "$fixture/results.json" -Raw | ConvertFrom-Json).results
    if ($rows.Count -ne 2 -or $rows[0].ok -or $rows[0].boot_diagnostics[0].invalid_stop_markers -ne 1 -or
        $rows[0].error -cne 'Full pack boot lacks two measured starts, two valid normal stops or an exact seed' -or
        $rows[1].ok -or $rows[1].boot_diagnostics[0].unexpected -ne 1 -or
        $rows[1].error -cne 'Full pack boot has unexpected server diagnostics') {
        throw 'accepted a malformed stop or wrong creation seed'
    }
    # Each interleaved trial retains its own diagnostic receipt. A later
    # genuine failure invalidates the row without losing the first receipt.
    $params.BootPairs = 2
    $params.PortBase = 39000
    & "$dir/perf-suite.ps1" @params
    $rows = (Get-Content "$fixture/results.json" -Raw | ConvertFrom-Json).results
    if ($rows.Count -ne 2 -or $rows[0].ok -or $rows[0].metrics -or $rows[0].repeats -or
        $rows[0].boot_diagnostics.Count -ne 2 -or ($rows[0].boot_diagnostics.unexpected -join ',') -cne '0,1' -or
        !$rows[1].ok -or $rows[1].repeats.Count -ne 1 -or $rows[1].boot_diagnostics.Count -ne 2 -or
        ($rows[1].boot_diagnostics.unexpected -join ',') -cne '0,0') {
        throw 'full boot lost an earlier trial receipt or retained failed metrics'
    }
    $params.BootPairs = 1
    $params.PortBase = 40000
    & "$dir/perf-suite.ps1" @params
    $rows = (Get-Content "$fixture/results.json" -Raw | ConvertFrom-Json).results
    if ($rows.Count -ne 2 -or $rows[0].ok -or $rows[0].boot_diagnostics[0].unexpected -ne 10 -or
        $rows[0].boot_diagnostics[0].first_diagnostics.Count -ne 8 -or
        @($rows[0].boot_diagnostics[0].first_diagnostics | Where-Object after_normal_stops -ne 2).Count -or
        !$rows[1].ok) {
        throw 'ignored trailing diagnostics or failed to bound the receipt'
    }
    # The same actual warning remains informational outside the full-pack boot qualification.
    $params.Only = @('full/suite/explore-5')
    $params.PortBase = 33000
    & "$dir/perf-suite.ps1" @params
    $rows = (Get-Content "$fixture/results.json" -Raw | ConvertFrom-Json).results
    if ($rows.Count -ne 2 -or !$rows[0].ok -or $rows[0].metrics.warn_lines -ne 3 -or
        !$rows[1].ok -or $rows[0].boot_diagnostics -or $rows[1].boot_diagnostics) {
        throw 'display carrier warning changed ordinary full-pack benchmark behavior'
    }
    $params.Only = @('none/perf-boot')
    $params.PortBase = 32998
    & "$dir/perf-suite.ps1" @params
    $rows = (Get-Content "$fixture/results.json" -Raw | ConvertFrom-Json).results
    if ($rows.Count -ne 3 -or $rows[1].subject -ne 'main' -or !$rows[1].ok -or
        $rows[1].metrics.warn_lines -ne 3 -or !$rows[0].ok -or !$rows[2].ok -or
        @($rows | Where-Object { $_.boot_diagnostics }).Count) {
        throw 'display carrier warning changed no-mod boot comparison behavior'
    }
    # Wrapper integration remains entirely synthetic: the same mock scenario
    # receives the stock mode and an absent directory. Do not hash a parent's
    # explicitly nonexistent release JAR even after a successful receipt.
    $oldJars = $env:MODDEDMC_ASSET_JARS
    try {
        $env:MODDEDMC_ASSET_JARS = Join-Path $fixture 'not-a-real-release.jar'
        $stock = @{
            Scenario = "$fixture/tests/bench/perf-boot.txt"; Server = $exe; ServerCommit = $sha
            ModsDirectory = "$fixture/mods"; RequiredMmcCount = 3; PackagedAssetsOnly = $true
            Port = 35002; Keep = $true
        }
        $summaryPath = & "$dir/perf.ps1" @stock | Select-Object -Last 1
        $summary = Get-Content -LiteralPath $summaryPath -Raw | ConvertFrom-Json
        $raw = Join-Path (Split-Path $summaryPath -Parent) 'scenario.log'
        $receipt = $summary.inputs.packaged_asset_receipt
        if ($summary.inputs.packaged_assets_only -ne $true -or $summary.inputs.required_mmc_count -ne 3 -or
            @($summary.inputs.mods).Count -ne 3 -or @($summary.inputs.declared_mods).Count -ne 3 -or
            @($summary.inputs.asset_jars).Count -ne 0 -or
            $receipt.boots -ne 2 -or $receipt.local_asset_jar_admissions_or_failures -ne 0 -or
            $receipt.log_sha256 -cne (Get-FileHash -LiteralPath $raw).Hash.ToLowerInvariant() -or
            $env:MODDEDMC_ASSET_JARS -cne (Join-Path $fixture 'not-a-real-release.jar')) {
            throw 'Packaged-only benchmark did not retain an exact independent raw-log receipt'
        }
        # Failed opt-in receipts preserve the owned scratch data even without
        # -Keep. A future operator may inspect their real raw failure.
        $stock.Keep = $false
        $runFolder = Join-Path $fixture 'run/perf'
        foreach ($port in 35004, 35006, 35008, 35010, 35012, 35014, 35016, 35018) {
            $stock.Port = $port
            $priorRuns = @(Get-ChildItem -LiteralPath $runFolder -Directory | ForEach-Object FullName)
            $failure = $null
            try { & "$dir/perf.ps1" @stock | Out-Null }
            catch { $failure = $_.Exception.Message }
            $expected = switch ($port) {
                35006 { 'exact retained raw log' }
                35010 { 'measured native boot count' }
                { $_ -in 35012, 35014 } { 'Unexpected, changed or repeated packaged-only per-boot archive' }
                35016 { 'Missing packaged-only per-boot archive receipt' }
                35018 { 'Packaged-only benchmark staged archive bytes changed' }
                default { 'Missing, repeated or invalid packaged-only scenario receipt' }
            }
            if ($failure -notmatch [regex]::Escape($expected)) { throw "Expected $port receipt refusal, got $failure" }
            $newRuns = @(Get-ChildItem -LiteralPath $runFolder -Directory | Where-Object FullName -notin $priorRuns)
            if ($newRuns.Count -ne 1 -or
                -not (Test-Path -LiteralPath (Join-Path $newRuns[0].FullName 'world/level.dat') -PathType Leaf) -or
                -not (Test-Path -LiteralPath (Join-Path $newRuns[0].FullName 'mods/create.mmc') -PathType Leaf)) {
                throw "Unqualified packaged-only run $port lost its staged evidence"
            }
        }
        $stock.Port = 35020
        $summaryPath = & "$dir/perf.ps1" @stock | Select-Object -Last 1
        $qualified = Split-Path $summaryPath -Parent
        if (-not (Test-Path -LiteralPath (Join-Path $qualified 'scenario.log') -PathType Leaf) -or
            (Test-Path -LiteralPath (Join-Path $qualified 'world')) -or
            (Test-Path -LiteralPath (Join-Path $qualified 'mods'))) {
            throw 'Qualified packaged-only run did not keep just its intended evidence'
        }
        [void]$stock.Remove('RequiredMmcCount')
        $failure = $null
        try { & "$dir/perf.ps1" @stock | Out-Null }
        catch { $failure = $_.Exception.Message }
        if ($failure -notmatch 'requires a pinned native moddedmc server') { throw 'Missing explicit package count was admitted' }
    } finally {
        $env:MODDEDMC_ASSET_JARS = $oldJars
    }
    Write-Host 'Packaged-only performance receipt wrapper passed'
    # The actor-scale receipt design is data only; its missing state observer
    # must not silently become an enabled workload or lose a mode-zero case.
    $plan = Get-Content -LiteralPath (Join-Path $root 'docs/perf/saints-dragon-scale-plan.json') -Raw | ConvertFrom-Json
    if ($plan.schema -ne 1 -or $plan.issue -ne 2512 -or $plan.status -cne 'inert-unqualified' -or
        $plan.benchmark_enabled -ne $false -or $plan.scope -cne 'noncombat' -or
        $plan.full_window_state_observer.status -cne 'missing' -or
        $plan.proposed_settings.debug_overlay_during_measurement -ne $false) {
        throw 'Unqualified actor-scale plan incorrectly admits a benchmark'
    }
    $expectedCases = @(foreach ($mode in 'idle', 'flying') {
        foreach ($count in 0, 1, 10, 50, 100) { "$mode-$count" }
    })
    if (($plan.cases.id -join ',') -cne ($expectedCases -join ',') -or
        @($plan.cases | Where-Object mode_baseline).Count -ne 2 -or
        @($plan.cases | Where-Object { $_.actors -eq 0 -and $_.mode_baseline }).Count -ne 2 -or
        'flight_active' -cnotin $plan.full_window_state_observer.required_fields -or
        'actual_actor_state_samples_digest' -cnotin $plan.required_receipt.actor_and_view -or
        'debug_overlay_frames_zero' -cnotin $plan.required_receipt.measurement) {
        throw 'Incomplete actor-scale case or full-window receipt design'
    }
    Write-Host 'Inert Saints Dragons scale receipt plan passed'
    Write-Host 'Performance comparison runner passed'
} finally {
    if ((Split-Path $dir -Parent) -eq $fixture -and (Split-Path $fixture -Leaf) -like 'perf-test-*') {
        Remove-Item -LiteralPath $fixture -Recurse -Force
    }
}
