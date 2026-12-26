# Run the published benchmark suite and write one JSON record for the performance history.
#   pwsh scripts/perf-suite.ps1 -Server <pack-dev> -BotExe <moddedmc-bot> -ModsDirectory <all .mmc> -Out record.json
# Pass the manifest from perf_reference.py and the other two servers to compare each workload in turn.
param(
    [Parameter(Mandatory)] [string]$Server,
    [Parameter(Mandatory)] [string]$BotExe,
    [Parameter(Mandatory)] [string]$ModsDirectory,
    [Parameter(Mandatory)] [string]$Out,
    [string]$ServerCommit = $(git rev-parse HEAD),
    [string]$RunUrl = '',
    [string]$Reference,
    [string]$PreviousServer,
    [string]$PreviousModsDirectory,
    [string]$JavaExe,
    [string]$VanillaJar,
    [switch]$IndividualMods,
    [switch]$KeepRuns,
    [ValidateRange(1, 5)] [int]$BootPairs = 1,
    [ValidateRange(1024, 65000)] [int]$PortBase = 25600,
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

function Get-Archives($directory) {
    $files = @(Get-ChildItem -LiteralPath $directory -Filter '*.mmc' -File | Sort-Object Name)
    if (!$files) { throw "No .mmc archives in $directory" }
    if ($Reference -and 'create.mmc' -notin $files.Name) { throw "Missing Create in $directory" }
    $files
}

$archives = @{ main = @(Get-Archives $ModsDirectory) }
$subjects = [ordered]@{ main = @{ Server = $Server; ServerCommit = $ServerCommit } }
if ($Reference) {
    $ref = Get-Content -Raw -LiteralPath $Reference | ConvertFrom-Json
    if ($ref.main -cne $ServerCommit -or $ref.commit -cnotmatch '^[a-f0-9]{40}$' -or $ref.merges.Count -ne 10) {
        throw 'The performance reference must describe ten merges ending at the measured main'
    }
    $archives.previous = @(Get-Archives $PreviousModsDirectory)
    $subjects = [ordered]@{
        java = @{ JavaExe = $JavaExe; VanillaJar = $VanillaJar }
        main = $subjects.main
        previous = @{ Server = $PreviousServer; ServerCommit = $ref.commit }
    }
    $matrix[0][1] += 'ci-perf-gate'
    $matrix[1][1] += 'p1-create-factory-304', 'p1-create-train-10', 'p1-create-windmill-1000', 'p1-create-shafts'
}
if ($IndividualMods) {
    foreach ($id in $archives.main.BaseName | Where-Object { $_ -ne 'create' }) {
        $matrix += ,@("mod/$id", @('perf-boot', 'suite/idle-player'))
    }
}

function Get-StoredChunks($world) {
    if (!(Test-Path -LiteralPath $world -PathType Container)) { return $null }
    $chunks = 0
    foreach ($file in Get-ChildItem -LiteralPath $world -Recurse -File -Filter 'r.*') {
        if ($file.Directory.Name -ne 'region') { continue }
        if ($file.Extension -notin '.mca', '.pump') { return $null }
        $anvil = $file.Extension -eq '.mca'
        $stream = [IO.File]::OpenRead($file.FullName)
        try {
            $head = [byte[]]::new($(if ($anvil) { 4096 } else { 160 }))
            if ($stream.Read($head, 0, $head.Length) -ne $head.Length) { return $null }
        } finally { $stream.Dispose() }
        if ($anvil) {
            # The first Anvil sector has 1,024 big-endian sector offsets and lengths.
            if ($file.Length -lt 8192) { return $null }
            for ($i = 0; $i -lt 4096; $i += 4) {
                $offset = 65536L * $head[$i] + 256 * $head[$i + 1] + $head[$i + 2]
                $length = $head[$i + 3]
                if (!$offset -and !$length) { continue }
                if ($offset -lt 2 -or !$length -or ($offset + $length) * 4096 -gt $file.Length) { return $null }
                $chunks++
            }
            continue
        }
        # Pump v3 keeps a 1024-bit presence bitmap after its 32-byte header.
        if ([Text.Encoding]::ASCII.GetString($head, 0, 4) -ne 'PUMP' -or $head[7] -ne 3) { return $null }
        for ($i = 32; $i -lt 160; $i++) { for ($b = $head[$i]; $b; $b = $b -band ($b - 1)) { $chunks++ } }
    }
    $chunks
}

function Get-Median($values) {
    $sorted = @($values | Where-Object { $null -ne $_ } | Sort-Object)
    if (!$sorted.Count) { return $null }
    $mid = [int][Math]::Floor($sorted.Count / 2)
    if ($sorted.Count % 2) { $sorted[$mid] } else { ($sorted[$mid - 1] + $sorted[$mid]) / 2 }
}

# Use the same exact offline engine notices already reviewed in port_checks.py.
# Do not admit a wildcard (including a changed asset/registration error).
# Only perf-boot uses this: its fixture has exactly two normal start/stop pairs.
function Get-FullBootDiagnostics($lines, $seed) {
    $allowed = @(
        'WARN Pumpkin is currently under heavy development!',
        'WARN The input is not a TTY; falling back to simple logger and ignoring `use_tty` setting',
        'ERROR Failed to fetch Bedrock OIDC keys: Public key build failed: error sending request for url (https://client.discovery.minecraft-services.net/api/v1.0/discovery/MinecraftPE/builds/1.0.0.0)'
    )
    $seedPresent = $seed -is [long] -or $seed -is [int]
    $freshWorld = if ($seedPresent) {
        "WARN No level.dat in world, creating a new world with seed $(([long]$seed).ToString([Globalization.CultureInfo]::InvariantCulture))"
    } else { $null }
    $normalStops = 0
    $invalidStops = 0
    $accepted = 0
    $unexpected = 0
    $lineNumber = 0
    $firstDiagnostics = [System.Collections.Generic.List[object]]::new()
    $pattern = [regex]::new('\A(?:\d{2}:\d{2}:\d{2}(?:\.\d+)?[ \t]+)?(WARN|ERROR|FATAL)(?:[ \t]+(.*))?\z')
    foreach ($line in $lines) {
        $lineNumber++
        # scenario.ps1 drains process stdout/stderr before adding this receipt.
        if ($line.StartsWith('[scenario] normal-stop', [StringComparison]::Ordinal)) {
            if ($line -ceq '[scenario] normal-stop exit-code=0') { $normalStops++ }
            else { $invalidStops++ }
            continue
        }
        # Match port_checks.py's outer whitespace normalization, not a substring.
        $match = $pattern.Match($line.Trim())
        if (!$match.Success) { continue }
        $level = $match.Groups[1].Value
        $message = "$level $($match.Groups[2].Value)"
        if ($normalStops -lt 2 -and ($allowed -ccontains $message -or
                ($normalStops -eq 0 -and $seedPresent -and $message -ceq $freshWorld))) {
            $accepted++
        } else {
            $unexpected++
            # The owned raw scenario log retains the complete message. Keep
            # only safe line/level/phase references in the published record.
            if ($firstDiagnostics.Count -lt 8) {
                $firstDiagnostics.Add([ordered]@{ line = $lineNumber; level = $level; after_normal_stops = $normalStops })
            }
        }
    }
    [ordered]@{
        normal_stops = $normalStops; invalid_stop_markers = $invalidStops; seed_present = $seedPresent
        allowed = $accepted; unexpected = $unexpected; first_diagnostics = @($firstDiagnostics.ToArray())
    }
}

function Get-Metrics($summaryPath, $directory, [bool]$fullBoot) {
    $s = Get-Content -LiteralPath $summaryPath -Raw | ConvertFrom-Json
    $m = [ordered]@{}
    $boots = @($s.boots | Where-Object event -eq 'ready')
    if ($boots.Count -ge 1) { $m.boot_fresh_s = $boots[0].seconds }
    if ($boots.Count -ge 2) { $m.boot_restart_s = $boots[1].seconds }
    $joins = @($s.joins)
    if ($joins) { $m.join_s = Get-Median ($joins | ForEach-Object seconds); $m.join_bytes = Get-Median ($joins | ForEach-Object tcp_bytes) }
    $window = @($s.windows) | Select-Object -Last 1
    if ($window) {
        if ($null -ne $window.tps) { $m.tps = $window.tps }
        $m.cpu_seconds = $window.cpu_seconds
        $m.cpu_pct_of_core = 100 * $window.cpu_seconds / $window.seconds
        $m.steady_rss_mb = $window.steady_rss_bytes / 1MB
        if ($window.steady_private_bytes) { $m.steady_private_mb = $window.steady_private_bytes / 1MB }
        # Both engines report samples explicitly tagged with their measurement window.
        $ticks = @($s.tick_windows | Where-Object window -eq $window.window)
        if ($ticks) {
            if ($s.inputs.tick_report_interval -eq 1) {
                $m.timed_ticks = ($ticks | Measure-Object ticks -Sum).Sum
            }
            $means = @($ticks | Where-Object { $null -ne $_.mean_ms })
            if ($means.Count) { $m.tick_mean_ms = ($means | Measure-Object mean_ms -Average).Average }
            $m.tick_p50_ms = Get-Median ($ticks | ForEach-Object p50_ms)
            $m.tick_p95_ms = Get-Median ($ticks | ForEach-Object p95_ms)
            $m.tick_p99_ms = Get-Median ($ticks | ForEach-Object p99_ms)
            $m.tick_max_ms = ($ticks | Measure-Object max_ms -Maximum).Maximum
        }
    }
    if ($s.peak_rss_bytes) { $m.peak_rss_mb = $s.peak_rss_bytes / 1MB }
    foreach ($probe in 'items', 'xp_orbs', 'perf_mobs') {
        if ($null -ne $s.probes.$probe) { $m["end_$probe"] = $s.probes.$probe }
    }
    $traffic = @($s.traffic)
    if ($traffic) { $m.wire_kib_per_min_per_player = ($traffic | Measure-Object bytes_per_minute -Average).Average / 1KB }
    $chunks = @($s.loaded_chunk_samples) | Select-Object -Last 1
    if ($null -ne $chunks) { $m.loaded_chunks = $chunks }
    $m.storage_mb = $s.storage.bytes / 1MB
    $stored = Get-StoredChunks (Join-Path $directory 'world')
    if ($null -ne $stored) { $m.stored_chunks = $stored }
    if ($stored -gt 0) { $m.bytes_per_chunk = $s.storage.bytes_by_file_kind.chunks / $stored }
    $logPath = Join-Path $directory 'scenario.log'
    $log = Get-Content -LiteralPath $logPath
    # Only count log levels. A bot disconnect after stop can mention an "os error".
    $warn = @($log | Where-Object { $_ -cmatch '\bWARN\b' })
    $err = @($log | Where-Object { $_ -cmatch '\bERROR\b' })
    $m.warn_lines = $warn.Count
    $m.error_lines = $err.Count
    # Distinct messages with numbers masked, so a new boot warning is visible on the page.
    $notes = @($warn + $err | ForEach-Object { ($_ -replace '^.*?\b(WARN|ERROR)\b\s*', '$1 ') -replace '\d+', 'N' } |
        Group-Object | Sort-Object @{ Expression = { $_.Name.StartsWith('ERROR') }; Descending = $true }, @{ Expression = 'Count'; Descending = $true } |
        Select-Object -First 8 | ForEach-Object { $_.Name.Substring(0, [Math]::Min(200, $_.Name.Length)) })
    $carrierOverflow = @($log | Where-Object {
        $_ -cmatch '\A(?:\d{2}:\d{2}:\d{2}(?:\.\d+)?[ \t]+)?WARN[ \t]+moddedmc: [1-9][0-9]* custom block states exceed the stock carrier pool and are drawn with display entities\z'
    }).Count
    $displayCarrierExhaustion = @($log | Where-Object {
        $_ -cmatch '\A(?:\d{2}:\d{2}:\d{2}(?:\.\d+)?[ \t]+)?WARN[ \t]+moddedmc: stock block display carriers exhausted\z'
    }).Count
    $measured = [ordered]@{
        metrics = $m; log_notes = $notes; carrier_overflow_warnings = $carrierOverflow
        display_carrier_exhaustion_warnings = $displayCarrierExhaustion
    }
    if ($fullBoot) {
        $measured.boot_diagnostics = Get-FullBootDiagnostics $log $s.inputs.seed
        $measured.boot_diagnostics.measured_ready = $boots.Count
        $measured.boot_diagnostics.log_sha256 = (Get-FileHash -LiteralPath $logPath -Algorithm SHA256).Hash.ToLowerInvariant()
    }
    $measured
}

function Get-FileDigest($path) {
    (Get-FileHash -LiteralPath $path -Algorithm SHA256).Hash.ToLowerInvariant()
}

# Stage only the selected mod and its declared dependencies. Each invocation owns its temp folder.
Add-Type -AssemblyName System.IO.Compression.FileSystem
function Get-ModFiles($files, $id) {
    $pending = [Collections.Generic.Queue[string]]::new()
    $pending.Enqueue($id)
    $seen = @{}
    while ($pending.Count) {
        $name = $pending.Dequeue()
        if ($seen[$name]) { continue }
        $seen[$name] = $true
        $file = $files | Where-Object BaseName -eq $name
        if (!$file) { throw "Missing mod $name" }
        $file
        $zip = [IO.Compression.ZipFile]::OpenRead($file.FullName)
        try {
            $reader = [IO.StreamReader]::new($zip.GetEntry('mod.json').Open())
            try { $manifest = $reader.ReadToEnd() | ConvertFrom-Json } finally { $reader.Dispose() }
            foreach ($dep in $manifest.dependencies) { $pending.Enqueue($dep) }
            # Older Create Crafts & Additions archives require create:kinetics at startup
            # without declaring the provider in mod.json.
            if ($name -eq 'createaddition') { $pending.Enqueue('create') }
        } finally { $zip.Dispose() }
    }
}

$cpu = if ($IsLinux -and (Test-Path /proc/cpuinfo)) {
    (Select-String -LiteralPath /proc/cpuinfo -Pattern '^model name\s*:\s*(.+)$' | Select-Object -First 1).Matches[0].Groups[1].Value.Trim()
} elseif ($env:OS -eq 'Windows_NT') { (Get-CimInstance Win32_Processor).Name } else { $env:PROCESSOR_IDENTIFIER }
$record = [ordered]@{
    schema = $(if ($Reference) { 2 } else { 1 })
    commit = $ServerCommit
    date = [DateTime]::UtcNow.ToString('o')
    run_url = $RunUrl
    runner = [ordered]@{ cpu = $cpu; logical_processors = [Environment]::ProcessorCount; os = [Environment]::OSVersion.VersionString }
    settings = [ordered]@{ seed = 20261126; view_distance = 10; simulation_distance = 10 }
    mod_sets = [ordered]@{ none = 0; create = @($archives.main | Where-Object BaseName -eq 'create').Count; full = $archives.main.Count }
    results = [Collections.Generic.List[object]]::new()
}

$staging = Join-Path $root "run/perf/archives-$([Guid]::NewGuid())"
$port = $PortBase
if ($Reference) {
    $record.reference = $ref
    $record.previous_mod_count = $archives.previous.Count
    $record.artifacts = [ordered]@{
        java = Get-FileDigest $VanillaJar
        main = Get-FileDigest $Server
        previous = Get-FileDigest $PreviousServer
        bot = Get-FileDigest $BotExe
    }
    $record.archives = [ordered]@{ main = [ordered]@{}; previous = [ordered]@{} }
    foreach ($role in 'main', 'previous') {
        foreach ($mod in $archives[$role]) {
            $record.archives[$role][$mod.BaseName] = Get-FileDigest $mod.FullName
        }
    }
    $jar = [IO.Compression.ZipFile]::OpenRead((Resolve-Path -LiteralPath $VanillaJar).Path)
    try {
        $reader = [IO.StreamReader]::new($jar.GetEntry('version.json').Open())
        try { $record.java_version = ($reader.ReadToEnd() | ConvertFrom-Json).id } finally { $reader.Dispose() }
    } finally { $jar.Dispose() }
    Write-Host 'Warming up the Java bundler before timing new worlds'
    $warm = & (Join-Path $PSScriptRoot 'perf.ps1') -JavaExe $JavaExe -VanillaJar $VanillaJar -Port $port -Scenario (Join-Path $bench 'perf-boot.txt') | Select-Object -Last 1
}

function Remove-BenchmarkWorld($summary) {
    # Preserve the inputs, samples, scenario log and summary for diagnosis.
    if ($KeepRuns) { return }
    $world = Join-Path (Split-Path $summary -Parent) 'world'
    if (!(Test-Path -LiteralPath $world)) { return }
    $resolved = (Resolve-Path -LiteralPath $world).Path
    $parent = (Resolve-Path -LiteralPath (Join-Path $root 'run/perf')).Path
    if ((Split-Path (Split-Path $resolved -Parent) -Parent) -ne $parent) { throw "Unexpected world path $resolved" }
    Remove-Item -LiteralPath $resolved -Recurse -Force
}

foreach ($entry in $matrix) {
    $set, $scenarios = $entry
    foreach ($scenario in $scenarios) {
        $id = "$set/$scenario"
        if ($Only -and -not ($Only | Where-Object { $id -like $_ })) { continue }
        # Interleave servers for repeated fresh/restart pairs. Each pair gets its own directory.
        $rounds = if ($scenario -eq 'perf-boot' -and $set -notlike 'mod/*') { $BootPairs } else { 1 }
        $bySubject = @{}
        foreach ($subject in (@($subjects.Keys) * $rounds)) {
            if ($subject -eq 'java' -and $set -ne 'none') { continue }
            $result = $bySubject[$subject]
            if ($result -and !$result.ok) { continue }
            if (!$result) {
                $result = [ordered]@{ set = $set; scenario = $scenario; ok = $false }
                if ($Reference) { $result.subject = $subject }
                $bySubject[$subject] = $result
                $record.results.Add($result)
            }
            $port += 2
            $started = [Diagnostics.Stopwatch]::StartNew()
            Write-Host "== $subject $id"
            try {
                # Keep: Get-Metrics counts stored chunks in the world, and Remove-BenchmarkWorld drops it afterwards.
                $perf = @{ Scenario = Join-Path $bench "$scenario.txt"; Port = $port; BotExe = $BotExe; Keep = $true } + $subjects[$subject]
                if ($set -eq 'full') {
                    $perf.ModsDirectory = $archives[$subject][0].DirectoryName
                    # The older pack can complete fewer than 100 ticks in 90 seconds.
                    $perf.PerTick = $scenario -in 'suite/explore-5', 'suite/explore-10'
                } elseif ($set -ne 'none') {
                    $files = @(Get-ModFiles $archives[$subject] ($set -replace '^mod/', ''))
                    $result.mods = @($files.BaseName)
                    $staged = Join-Path $staging "$subject-$($files[0].BaseName)"
                    if (!(Test-Path -LiteralPath $staged)) {
                        New-Item -ItemType Directory -Force -Path $staged | Out-Null
                        $files | Copy-Item -Destination $staged
                    }
                    $perf.ModsDirectory = $staged
                }
                $summary = & (Join-Path $PSScriptRoot 'perf.ps1') @perf | Select-Object -Last 1
                $fullBoot = $set -eq 'full' -and $scenario -eq 'perf-boot' -and $subject -ne 'java'
                $measured = Get-Metrics $summary (Split-Path $summary -Parent) $fullBoot
                if ($fullBoot) {
                    if (!$result.Contains('boot_diagnostics')) { $result.boot_diagnostics = @() }
                    $result.boot_diagnostics += ,$measured.boot_diagnostics
                    if ($measured.carrier_overflow_warnings -gt 0) {
                        $result.carrier_overflow_warnings = $measured.carrier_overflow_warnings
                    }
                    if ($measured.display_carrier_exhaustion_warnings -gt 0) {
                        $result.display_carrier_exhaustion_warnings = $measured.display_carrier_exhaustion_warnings
                    }
                    if ($measured.carrier_overflow_warnings -gt 0) {
                        throw 'Full pack exceeded the stock carrier pool'
                    }
                    if ($measured.display_carrier_exhaustion_warnings -gt 0) {
                        throw 'Full pack exhausted the stock block display carriers'
                    }
                    $diagnostics = $measured.boot_diagnostics
                    if ($diagnostics.normal_stops -ne 2 -or $diagnostics.measured_ready -ne 2 -or
                            $diagnostics.invalid_stop_markers -or !$diagnostics.seed_present) {
                        throw 'Full pack boot lacks two measured starts, two valid normal stops or an exact seed'
                    }
                    if ($diagnostics.unexpected -gt 0) {
                        throw 'Full pack boot has unexpected server diagnostics'
                    }
                }
                if ($scenario -eq 'perf-boot' -and ($null -eq $measured.metrics.boot_fresh_s -or
                        $null -eq $measured.metrics.boot_restart_s)) { throw 'Missing fresh or restart timing' }
                if ($result.ok) {
                    $result.repeats += ,$measured.metrics
                } else {
                    $result.metrics = $measured.metrics
                    if ($rounds -gt 1) { $result.repeats = @() }
                }
                $result.log_notes = @(@($result.log_notes) + $measured.log_notes | Where-Object { $_ } | Select-Object -Unique -First 8)
                $result.ok = $true
                Write-Host "   saved $summary"
            } catch {
                $result.ok = $false
                $result.Remove('metrics')
                $result.Remove('repeats')
                $result.error = ($_.Exception.Message -split "\r?\n")[0]
                Write-Host "   failed: $($result.error)"
            }
            $result.seconds = [Math]::Round([double]$result.seconds + $started.Elapsed.TotalSeconds, 1)
            [IO.File]::WriteAllText($Out, ($record | ConvertTo-Json -Depth 8 -Compress))
            if ($result.ok) { Remove-BenchmarkWorld $summary }
        }
    }
}
if (!$record.results.Count) { throw 'No selected benchmarks' }
$failed = @($record.results | Where-Object { -not $_.ok }).Count
Write-Host "Wrote $Out with $($record.results.Count) scenarios, $failed failed"
