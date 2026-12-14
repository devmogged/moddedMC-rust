# Run the published benchmark suite and write one JSON record for the performance history.
#   pwsh scripts/perf-suite.ps1 -Server <pack-dev> -BotExe <moddedmc-bot> -ModsDirectory <all .mmc> -Out record.json
# The same matrix runs without mods, with Create alone and with every mod, so a regression that only
# shows up in a full pack (#3544) is visible. One failed scenario is recorded and the rest still run.
param(
    [Parameter(Mandatory)] [string]$Server,
    [Parameter(Mandatory)] [string]$BotExe,
    [Parameter(Mandatory)] [string]$ModsDirectory,
    [Parameter(Mandatory)] [string]$Out,
    [string]$ServerCommit = $(git rev-parse HEAD),
    [string]$RunUrl = '',
    [string[]]$Only = @()  # set/scenario filters for local runs, e.g. none/perf-idle
)
$ErrorActionPreference = 'Stop'
$root = Split-Path $PSScriptRoot -Parent
$bench = Join-Path $root 'tests/bench'

$lag = 'lag-item-flood', 'lag-mob-farm', 'lag-redstone-clocks', 'lag-pistons', 'lag-villagers'
$players = 'suite/idle-player', 'suite/explore-1', 'suite/explore-5', 'suite/explore-10'
$matrix = @(
    @('none', (@('perf-boot', 'perf-idle') + $players + $lag)),
    @('create', @('perf-boot', 'suite/idle-player')),
    @('full', (@('perf-boot', 'perf-idle') + $players))
)

$allMods = @(Get-ChildItem -LiteralPath $ModsDirectory -Filter '*.mmc' -File | Sort-Object Name)
if (-not $allMods) { throw "No .mmc archives in $ModsDirectory" }
$create = $allMods | Where-Object Name -eq 'create.mmc'
$sets = @{ none = @(); create = @($create); full = $allMods }

function Get-PumpChunks($world) {
    # Pump v3 keeps a 1024-bit presence bitmap after its 32-byte header; older versions report null.
    $chunks = 0
    foreach ($file in Get-ChildItem -LiteralPath $world -Recurse -File -Filter 'r.*.pump' -ErrorAction SilentlyContinue) {
        if ($file.Directory.Name -ne 'region') { continue }
        $stream = [IO.File]::OpenRead($file.FullName)
        try {
            $head = [byte[]]::new(160)
            if ($stream.Read($head, 0, 160) -ne 160) { continue }
        } finally { $stream.Dispose() }
        if ([Text.Encoding]::ASCII.GetString($head, 0, 4) -ne 'PUMP' -or $head[7] -ne 3) { return $null }
        for ($i = 32; $i -lt 160; $i++) { for ($b = $head[$i]; $b; $b = $b -band ($b - 1)) { $chunks++ } }
    }
    $chunks
}

function Get-Median($values) {
    $sorted = @($values | Where-Object { $null -ne $_ } | Sort-Object)
    if (-not $sorted) { return $null }
    $mid = [int][Math]::Floor($sorted.Count / 2)
    if ($sorted.Count % 2) { $sorted[$mid] } else { ($sorted[$mid - 1] + $sorted[$mid]) / 2 }
}

function Get-Metrics($summaryPath, $directory) {
    $s = Get-Content -LiteralPath $summaryPath -Raw | ConvertFrom-Json
    $m = [ordered]@{}
    $boots = @($s.boots | Where-Object event -eq 'ready')
    if ($boots.Count -ge 1) { $m.boot_fresh_s = $boots[0].seconds }
    if ($boots.Count -ge 2) { $m.boot_restart_s = $boots[1].seconds }
    $joins = @($s.joins)
    if ($joins) { $m.join_s = Get-Median ($joins | ForEach-Object seconds); $m.join_bytes = Get-Median ($joins | ForEach-Object tcp_bytes) }
    $window = @($s.windows) | Select-Object -Last 1
    if ($window) {
        $m.tps = $window.tps
        $m.cpu_pct_of_core = 100 * $window.cpu_seconds / $window.seconds
        $m.steady_rss_mb = $window.steady_rss_bytes / 1MB
        if ($window.steady_private_bytes) { $m.steady_private_mb = $window.steady_private_bytes / 1MB }
        # Only the tick windows inside the measured period: at the measured TPS, one window is 100 ticks.
        $count = [Math]::Max(1, [int][Math]::Round($window.tps * $window.seconds / 100))
        $ticks = @($s.tick_windows) | Select-Object -Last $count
        if ($ticks) {
            $m.tick_mean_ms = ($ticks | Measure-Object mean_ms -Average).Average
            $m.tick_p50_ms = Get-Median ($ticks | ForEach-Object p50_ms)
            $m.tick_p95_ms = Get-Median ($ticks | ForEach-Object p95_ms)
            $m.tick_p99_ms = Get-Median ($ticks | ForEach-Object p99_ms)
            $m.tick_max_ms = ($ticks | Measure-Object max_ms -Maximum).Maximum
        }
    }
    if ($s.peak_rss_bytes) { $m.peak_rss_mb = $s.peak_rss_bytes / 1MB }
    $traffic = @($s.traffic)
    if ($traffic) { $m.wire_kib_per_min_per_player = ($traffic | Measure-Object bytes_per_minute -Average).Average / 1KB }
    $chunks = @($s.loaded_chunk_samples) | Select-Object -Last 1
    if ($null -ne $chunks) { $m.loaded_chunks = $chunks }
    $m.storage_mb = $s.storage.bytes / 1MB
    $stored = Get-PumpChunks (Join-Path $directory 'world')
    if ($stored) { $m.stored_chunks = $stored; $m.bytes_per_chunk = $s.storage.bytes_by_file_kind.chunks / $stored }
    $log = Get-Content -LiteralPath (Join-Path $directory 'scenario.log')
    $warn = @($log | Where-Object { $_ -match '\bWARN\b' })
    $err = @($log | Where-Object { $_ -match '\bERROR\b' })
    $m.warn_lines = $warn.Count
    $m.error_lines = $err.Count
    # Distinct messages with numbers masked, so a new boot warning is visible on the page.
    $notes = @($warn + $err | ForEach-Object { ($_ -replace '^.*?\b(WARN|ERROR)\b\s*', '$1 ') -replace '\d+', 'N' } |
        Group-Object | Sort-Object @{ Expression = { $_.Name.StartsWith('ERROR') }; Descending = $true }, @{ Expression = 'Count'; Descending = $true } |
        Select-Object -First 8 | ForEach-Object { $_.Name.Substring(0, [Math]::Min(200, $_.Name.Length)) })
    [ordered]@{ metrics = $m; log_notes = $notes }
}

$cpu = if ($IsLinux -and (Test-Path /proc/cpuinfo)) {
    (Select-String -LiteralPath /proc/cpuinfo -Pattern '^model name\s*:\s*(.+)$' | Select-Object -First 1).Matches[0].Groups[1].Value.Trim()
} else { $env:PROCESSOR_IDENTIFIER }
$record = [ordered]@{
    schema = 1
    commit = $ServerCommit
    date = [DateTime]::UtcNow.ToString('o')
    run_url = $RunUrl
    runner = [ordered]@{ cpu = $cpu; logical_processors = [Environment]::ProcessorCount; os = [Environment]::OSVersion.VersionString }
    settings = [ordered]@{ seed = 20261126; view_distance = 10; simulation_distance = 10 }
    mod_sets = [ordered]@{ none = 0; create = $sets.create.Count; full = $sets.full.Count }
    results = [Collections.Generic.List[object]]::new()
}

$port = 25600
foreach ($entry in $matrix) {
    $set, $scenarios = $entry
    $staged = $null
    if ($sets[$set].Count) {
        $staged = Join-Path ([IO.Path]::GetTempPath()) "perf-suite-mods-$set"
        Remove-Item -LiteralPath $staged -Recurse -Force -ErrorAction SilentlyContinue
        New-Item -ItemType Directory -Path $staged | Out-Null
        $sets[$set] | Copy-Item -Destination $staged
    }
    foreach ($scenario in $scenarios) {
        $id = "$set/$scenario"
        if ($Only -and -not ($Only | Where-Object { $id -like $_ })) { continue }
        $port++
        $started = [Diagnostics.Stopwatch]::StartNew()
        $result = [ordered]@{ set = $set; scenario = $scenario; ok = $false }
        Write-Host "== $id"
        try {
            $perf = @{
                Scenario = Join-Path $bench "$scenario.txt"; Port = $port; Server = $Server; ServerCommit = $ServerCommit
                BotExe = $BotExe
            }
            if ($staged) { $perf.ModsDirectory = $staged }
            $summary = & (Join-Path $PSScriptRoot 'perf.ps1') @perf | Select-Object -Last 1
            $measured = Get-Metrics $summary (Split-Path $summary -Parent)
            $result.metrics = $measured.metrics
            $result.log_notes = $measured.log_notes
            $result.ok = $true
        } catch {
            $result.error = ($_.Exception.Message -split "`n")[0]
            Write-Host "   failed: $($result.error)"
        }
        $result.seconds = [Math]::Round($started.Elapsed.TotalSeconds, 1)
        $record.results.Add($result)
        # Each run keeps its world under run/perf; drop it so a long suite doesn't fill the runner's disk.
        if ($result.ok) { Remove-Item -LiteralPath (Split-Path $summary -Parent) -Recurse -Force -ErrorAction SilentlyContinue }
    }
}

[IO.File]::WriteAllText($Out, ($record | ConvertTo-Json -Depth 8 -Compress))
$failed = @($record.results | Where-Object { -not $_.ok }).Count
Write-Host "Wrote ${Out}: $($record.results.Count) scenarios, $failed failed"
