# Run one benchmark with the scenario runner and keep its inputs, samples and summary (-Keep also keeps the world).
[CmdletBinding(DefaultParameterSetName = 'Subject')]
param(
    [Parameter(Mandatory)] [string]$Scenario,
    [Parameter(Mandatory)] [ValidateRange(1024, 65534)] [int]$Port,
    [Parameter(Mandatory, ParameterSetName = 'Subject')] [string]$Server,
    [Parameter(Mandatory, ParameterSetName = 'Subject')] [string]$ServerCommit,
    [Parameter(ParameterSetName = 'Subject')] [ValidateSet('moddedmc','pumpkin')] [string]$ServerName = 'moddedmc',
    [Parameter(ParameterSetName = 'Subject')] [string]$ModsDirectory,
    [Parameter(ParameterSetName = 'Subject')] [switch]$PerTick,
    [Parameter(ParameterSetName = 'Subject')] [switch]$PackagedAssetsOnly,
    [Parameter(ParameterSetName = 'Subject')] [ValidateRange(1, 65535)] [int]$RequiredMmcCount,
    [Parameter(Mandatory, ParameterSetName = 'Vanilla')] [string]$JavaExe,
    [Parameter(Mandatory, ParameterSetName = 'Vanilla')] [string]$VanillaJar,
    [Parameter(ParameterSetName = 'Vanilla')] [string]$JavaHeap = '4G',
    [string]$BotExe,
    [string]$HarnessExe,
    [long]$Seed = 20261126,
    [ValidateRange(3, 32)] [int]$ViewDistance = 10,
    [ValidateRange(3, 32)] [int]$SimulationDistance = 10,
    [ValidateRange(1, 1024)] [int]$MaxPlayers = 100,
    [switch]$Companion,
    [switch]$Uncompressed,
    # Keep the world and staged mods. By default only inputs, samples, the log and summary.json stay.
    [switch]$Keep
)
$ErrorActionPreference = 'Stop'
$directory = $null
$packagedLogVerified = $false
$packagedReceiptVerified = $false
function Remove-RunWorld {
    # A refused fresh packaged-only start has not established ownership.
    # Keep its partial evidence rather than clearing an unverified directory.
    if ($Keep -or -not $directory -or ($PackagedAssetsOnly -and -not $packagedReceiptVerified)) { return }
    foreach ($name in 'world', 'mods') {
        $path = Join-Path $directory $name
        if (Test-Path -LiteralPath $path) { Remove-Item -LiteralPath $path -Recurse -Force }
    }
}
# Ordinary failed runs drop their world; packaged-only failures retain their unqualified evidence.
trap { Remove-RunWorld; break }
$root = Split-Path $PSScriptRoot -Parent
$vanilla = $PSCmdlet.ParameterSetName -eq 'Vanilla'
if ($PackagedAssetsOnly -and ($vanilla -or $ServerName -ne 'moddedmc' -or -not $ModsDirectory -or -not $RequiredMmcCount)) {
    throw '-PackagedAssetsOnly requires a pinned native moddedmc server, -ModsDirectory and -RequiredMmcCount'
}
if ($RequiredMmcCount -and -not $PackagedAssetsOnly) {
    throw '-RequiredMmcCount on perf.ps1 requires -PackagedAssetsOnly'
}
$Scenario = (Resolve-Path -LiteralPath $Scenario).Path
$botSteps = Select-String -LiteralPath $Scenario -Pattern '^\s*botstart\s+' -Quiet
if ($botSteps -and -not $BotExe) { throw '-BotExe is required by this scenario' }

function Get-Artifact($path) {
    $file = Get-Item -LiteralPath $path
    @{ path = $file.FullName; bytes = $file.Length; sha256 = (Get-FileHash -LiteralPath $file.FullName -Algorithm SHA256).Hash.ToLowerInvariant() }
}

function Save-Json($path, $value) {
    [IO.File]::WriteAllText($path, ($value | ConvertTo-Json -Depth 12))
}

function Get-DeclaredPackagedMods([string]$Directory, [int]$Count) {
    $folder = Get-Item -LiteralPath $Directory -Force -ErrorAction Stop
    if (-not $folder.PSIsContainer -or ($folder.Attributes -band [IO.FileAttributes]::ReparsePoint)) {
        throw 'Packaged-only benchmark requires a regular explicit mods directory'
    }
    $files = @(Get-ChildItem -LiteralPath $Directory -File -Force -Filter '*.mmc' | Sort-Object Name)
    if ($files.Count -ne $Count -or @($files | Where-Object {
        $_.Extension -cne '.mmc' -or ($_.Attributes -band [IO.FileAttributes]::ReparsePoint)
    }).Count) { throw 'Packaged-only benchmark requires the complete declared regular .mmc set' }
    foreach ($file in $files) {
        $artifact = Get-Artifact $file.FullName
        $artifact.name = $file.Name
        $artifact
    }
}

# scenario.ps1 already verified the complete, bounded raw log. Bind its exact
# single success receipt to the bytes retained by this benchmark wrapper.
function Get-VerifiedPackagedReceipt([string[]]$Receipts, [string]$LogPath, [object[]]$DeclaredMods) {
    if ($Receipts.Count -ne 1) { throw 'Missing, repeated or invalid packaged-only scenario receipt' }
    $match = [regex]::Match($Receipts[0], '^\[scenario\] packaged-assets-only: ([1-9]\d{0,3}) complete normal boots, 0 local asset JAR admission/failure lines, log SHA256=([0-9A-F]{64})$')
    if (-not $match.Success) { throw 'Missing, repeated or invalid packaged-only scenario receipt' }
    $boots = [int]$match.Groups[1].Value
    $hash = $match.Groups[2].Value
    $log = Get-Item -LiteralPath $LogPath -ErrorAction Stop
    if ($boots -gt 1024 -or $log.PSIsContainer -or ($log.Attributes -band [IO.FileAttributes]::ReparsePoint)) {
        throw 'Packaged-only receipt does not identify the exact retained raw log'
    }
    $stream = [IO.File]::Open($LogPath, [IO.FileMode]::Open, [IO.FileAccess]::Read, [IO.FileShare]::Read)
    try {
        $size = $stream.Length
        if ($size -lt 1 -or $size -gt 64MB) {
            throw 'Packaged-only receipt does not identify the exact retained raw log'
        }
        $bytes = [byte[]]::new([int]$size)
        $read = 0
        while ($read -lt $bytes.Length) {
            $n = $stream.Read($bytes, $read, $bytes.Length - $read)
            if ($n -le 0) { throw 'Packaged-only receipt log was truncated' }
            $read += $n
        }
        if ($stream.ReadByte() -ne -1) { throw 'Packaged-only receipt log grew while reading' }
    } finally { $stream.Dispose() }
    $sha = [Security.Cryptography.SHA256]::Create()
    try { $actual = [BitConverter]::ToString($sha.ComputeHash($bytes)).Replace('-', '') }
    finally { $sha.Dispose() }
    if ($actual -cne $hash) { throw 'Packaged-only receipt does not identify the exact retained raw log' }

    # The verified raw log stamps each archive before each boot marker. Refuse
    # missing, changed, extra or repeated package identities on any boot, not
    # merely the count. Parse exactly the bytes used for the digest above.
    $expected = [Collections.Generic.Dictionary[string,string]]::new([StringComparer]::Ordinal)
    foreach ($package in $DeclaredMods) { $expected.Add($package.name, $package.sha256) }
    $seen = [Collections.Generic.HashSet[string]]::new([StringComparer]::Ordinal)
    $text = ([Text.UTF8Encoding]::new($false, $true)).GetString($bytes)
    if ($text.Length -and $text[0] -eq [char]0xFEFF) { $text = $text.Substring(1) }
    $reader = [IO.StringReader]::new($text)
    $observedBoots = 0
    try {
        while ($null -ne ($line = $reader.ReadLine())) {
            if ($line.StartsWith('[mods] SHA256 ', [StringComparison]::Ordinal)) {
                $entry = [regex]::Match($line, '^\[mods\] SHA256 ([0-9A-F]{64}) (.+)$')
                if (-not $entry.Success) { throw 'Invalid packaged-only per-boot archive receipt' }
                $name = $entry.Groups[2].Value
                if (-not $expected.ContainsKey($name) -or $expected[$name] -cne $entry.Groups[1].Value.ToLowerInvariant() -or
                    -not $seen.Add($name)) { throw 'Unexpected, changed or repeated packaged-only per-boot archive' }
            } elseif ($line.StartsWith('[scenario] packaged-assets-only=', [StringComparison]::Ordinal)) {
                $observedBoots++
                if ($line -cne "[scenario] packaged-assets-only=1 boot=$observedBoots" -or $seen.Count -ne $expected.Count) {
                    throw 'Missing packaged-only per-boot archive receipt'
                }
                $seen.Clear()
            }
        }
    } finally { $reader.Dispose() }
    if ($observedBoots -ne $boots -or $seen.Count) { throw 'Packaged-only archive receipts do not match the complete boots' }
    @{ boots = $boots; log_sha256 = $hash.ToLowerInvariant(); local_asset_jar_admissions_or_failures = 0 }
}

function Assert-PackagedModSet([object[]]$Declared, [object[]]$Staged) {
    $expected = [Collections.Generic.Dictionary[string,string]]::new([StringComparer]::Ordinal)
    foreach ($package in $Declared) { $expected.Add($package.name, $package.sha256) }
    if ($Staged.Count -ne $expected.Count) { throw 'Packaged-only benchmark staged archive count changed' }
    foreach ($package in $Staged) {
        $name = [IO.Path]::GetFileName($package.path)
        if (-not $expected.ContainsKey($name) -or $package.sha256 -cne $expected[$name]) {
            throw 'Packaged-only benchmark staged archive bytes changed'
        }
        [void]$expected.Remove($name)
    }
}

function Get-FrameDeltas($first, $last, $botName) {
    foreach ($entry in $last.PSObject.Properties) {
        $before = @(0L, 0L)
        $previous = $first.PSObject.Properties[$entry.Name]
        if ($previous) { $before = $previous.Value }
        $count = $entry.Value[0] - $before[0]
        $bytes = $entry.Value[1] - $before[1]
        if ($count -lt 0 -or $bytes -lt 0) { throw "Traffic reset for $botName" }
        if ($count) { @{ name = $entry.Name; frames = $count; wire_bytes = $bytes } }
    }
}

function Get-Traffic($lines, $packetNames) {
    $snapshots = foreach ($line in $lines) {
        if ($line -match '^\[bot\] traffic (\{.*\})$') { $Matches[1] | ConvertFrom-Json }
    }
    foreach ($group in $snapshots | Group-Object name) {
        if ($group.Count -ne 2) { throw "Expected two traffic snapshots for $($group.Name), got $($group.Count)" }
        $first, $last = $group.Group
        $seconds = $last.elapsed_seconds - $first.elapsed_seconds
        if ($seconds -le 0) { throw "Reversed traffic snapshots for $($group.Name)" }
        $frames = @(Get-FrameDeltas $first.play_frames $last.play_frames $group.Name | ForEach-Object {
            $id = [int]$_.name
            @{ packet_id = $id; packet = $packetNames[$id]; frames = $_.frames; wire_bytes = $_.wire_bytes }
        })
        $sum = [long]($frames | ForEach-Object { $_.wire_bytes } | Measure-Object -Sum).Sum
        $customPayloads = @(Get-FrameDeltas $first.custom_payload_channels $last.custom_payload_channels $group.Name | ForEach-Object {
            @{ channel = $_.name; frames = $_.frames; wire_bytes = $_.wire_bytes }
        })
        $secondSamples = @($last.second_wire_bytes | Where-Object { $null -ne $_ })
        $sortedSeconds = @($secondSamples | Sort-Object)
        @{
            name = $group.Name; seconds = $seconds; wire_bytes = $sum; bytes_per_minute = $sum * 60 / $seconds
            frames_by_packet_id = $frames; custom_payload_channels = $customPayloads
            second_wire_bytes = $secondSamples
            p95_bytes_per_second = $(if ($sortedSeconds.Count) { $sortedSeconds[[int][Math]::Ceiling(0.95 * $sortedSeconds.Count) - 1] })
            peak_bytes_per_second = $(if ($sortedSeconds.Count) { $sortedSeconds[-1] })
        }
    }
}

function Get-TickWindows($lines, [bool]$vanilla) {
    $window = 0
    $active = $false
    $firstRustWindow = $false
    $durations = [Collections.Generic.List[double]]::new()
    foreach ($line in $lines) {
        if ($line -eq '[perf] window start') { $window++; $active = $true; $firstRustWindow = $true; $javaMean = $null }
        if ($line -eq '[perf] window end') {
            $active = $false
            # Single-tick reports let an overloaded server finish fewer than 100 ticks.
            # Match the host's sorted 100-tick windows, using a short sample only if
            # there is no complete window. The first report can overlap warmup.
            $size = [Math]::Min(100, $durations.Count)
            for ($i = 0; $size -and $i + $size -le $durations.Count; $i += $size) {
                $group = $durations.GetRange($i, $size).ToArray()
                [Array]::Sort($group)
                @{
                    window = $window; ticks = $size; mean_ms = ($group | Measure-Object -Average).Average
                    p50_ms = $group[[Math]::Floor($size * 0.50)]; p95_ms = $group[[Math]::Floor($size * 0.95)]
                    p99_ms = $group[[Math]::Floor($size * 0.99)]; max_ms = $group[-1]
                }
            }
            $durations.Clear()
        }
        if (-not $active) { continue }
        if ((-not $vanilla) -and $line -match 'tick-stats ticks=(\d+) mean_ms=([\d.]+) p50_ms=([\d.]+) p95_ms=([\d.]+) p99_ms=([\d.]+) max_ms=([\d.]+)') {
            if ($firstRustWindow) { $firstRustWindow = $false; continue }
            if ($Matches[1] -eq '1') { $durations.Add([double]$Matches[2]); continue }
            @{ window = $window; ticks = [int]$Matches[1]; mean_ms = [double]$Matches[2]; p50_ms = [double]$Matches[3]; p95_ms = [double]$Matches[4]; p99_ms = [double]$Matches[5]; max_ms = [double]$Matches[6] }
        } elseif ($vanilla -and $line -match 'Average time per tick: ([\d.]+)ms') {
            $javaMean = [double]$Matches[1]
        } elseif ($vanilla -and $line -match 'Percentiles: P50: ([\d.]+)ms P95: ([\d.]+)ms P99: ([\d.]+)ms\. Sample: (\d+)') {
            $p99 = [double]$Matches[3]
            $ticks = [int]$Matches[4]
            # Vanilla indexes sorted samples at floor(0.99 * n), which is the last sample when n <= 100.
            @{ window = $window; ticks = $ticks; mean_ms = $javaMean; p50_ms = [double]$Matches[1]; p95_ms = [double]$Matches[2]; p99_ms = $p99; max_ms = $(if ($ticks -le 100) { $p99 }) }
            $javaMean = $null
        }
    }
}

function Get-MedianBytes($values) {
    $sorted = @($values | Where-Object { $null -ne $_ } | Sort-Object)
    if ($sorted.Count) {
        ($sorted[[math]::Floor(($sorted.Count - 1) / 2)] + $sorted[[math]::Floor($sorted.Count / 2)]) / 2
    }
}

function Get-WindowSummaries($samples, $clock) {
    $windowEnds = @($samples | Where-Object event -eq 'window_end').Count
    $window = 0
    $memory = [Collections.Generic.List[object]]::new()
    foreach ($sample in $samples) {
        if ($sample.event -eq 'memory') { $memory.Add($sample) }
        if ($sample.event -ne 'window_end') { continue }
        $tps = if ($clock.Count -eq 2 * $windowEnds) { ($clock[2 * $window + 1] - $clock[2 * $window]) / $sample.seconds }
        $steady = @($memory | Select-Object -Last 60)
        @{
            window = ++$window; seconds = $sample.seconds; cpu_seconds = $sample.cpu_seconds; tps = $tps
            steady_rss_bytes = Get-MedianBytes $steady.rss_bytes; end_rss_bytes = $steady[-1].rss_bytes
            steady_private_bytes = Get-MedianBytes $steady.private_bytes; end_private_bytes = $steady[-1].private_bytes
            steady_anon_bytes = Get-MedianBytes $steady.anon_bytes; steady_file_bytes = Get-MedianBytes $steady.file_bytes
        }
        $memory.Clear()
    }
}

function Get-Storage($world) {
    $categories = @{}
    foreach ($file in Get-ChildItem -LiteralPath $world -File -Recurse) {
        $parts = $file.FullName.Substring($world.Length + 1) -split '[\\/]'
        $kind = switch -Regex ($parts[-1]) {
            '^r\.-?\d+\.-?\d+\.' { if ($parts[-2] -in 'entities', 'poi') { $parts[-2] } else { 'chunks' }; break }
            '^c\.-?\d+\.-?\d+\.mcc$' { if ($parts[-2] -in 'entities', 'poi') { $parts[-2] } else { 'chunks' }; break }
            default { 'other' }
        }
        $categories[$kind] += $file.Length
    }
    @{ bytes = ($categories.Values | Measure-Object -Sum).Sum; bytes_by_file_kind = $categories }
}

$exe = if ($vanilla) { Get-Artifact $JavaExe } else { Get-Artifact $Server }
$engine = if ($vanilla) { 'vanilla' } else { $ServerName }
$run = "run/perf/$engine-$(Get-Date -Format 'yyyyMMdd-HHmmss-fff')"
if ($PackagedAssetsOnly) { $run += "-$([guid]::NewGuid().ToString('N'))" }
$directory = Join-Path $root $run
if (-not $PackagedAssetsOnly) { New-Item -ItemType Directory -Path $directory | Out-Null }
function Get-CpuName {
    if ($IsLinux -and (Test-Path -LiteralPath '/proc/cpuinfo')) {
        foreach ($line in Get-Content -LiteralPath '/proc/cpuinfo' -ErrorAction SilentlyContinue) {
            if ($line -match '^model name\s*:\s*(.+)$') { return $Matches[1].Trim() }
        }
        return 'Linux CPU'
    }
    if ($IsMacOS) {
        $name = (& sysctl -n machdep.cpu.brand_string 2>$null)
        if ($name) { return $name.Trim() }
        return 'macOS CPU'
    }
    return (Get-CimInstance Win32_Processor).Name
}

$manifest = [ordered]@{
    engine = $engine; scenario = Get-Artifact $Scenario; exe = $exe; seed = $Seed
    view_distance = $ViewDistance; simulation_distance = $SimulationDistance; max_players = $MaxPlayers; port = $Port
    compression_threshold = $(if ($Uncompressed) { -1 } else { 256 })
    harness_commit = (git -C $root rev-parse HEAD); cpu = (Get-CpuName)
    logical_processors = [Environment]::ProcessorCount; os = [Environment]::OSVersion.VersionString
    started_utc = [DateTime]::UtcNow.ToString('o')
}
$argsForScenario = @{
    Scenario = $Scenario; RunDir = $run; Fresh = $true; Keep = $true; Benchmark = $true; Port = $Port; Seed = $Seed
    Exe = $exe.path; ViewDistance = $ViewDistance; SimulationDistance = $SimulationDistance; MaxPlayers = $MaxPlayers; Compression = -not $Uncompressed
}
if ($vanilla) {
    if ($JavaHeap -notmatch '^\d+[MmGg]$') { throw '-JavaHeap requires a size such as 4G' }
    $manifest.jar = Get-Artifact $VanillaJar
    $argsForScenario.Vanilla = $true
    $bundlerCache = Join-Path (Split-Path $manifest.jar.path -Parent) 'META-INF'
    $argsForScenario.ExeArgs = '-Xms256M -Xmx{0} "-DbundlerRepoDir={1}" -jar "{2}" nogui' -f $JavaHeap, $bundlerCache, $manifest.jar.path
    $manifest.java_args = $argsForScenario.ExeArgs
} else {
    $manifest.server_commit = $ServerCommit
    if ($ModsDirectory) { $argsForScenario.ModsDirectory = (Resolve-Path -LiteralPath $ModsDirectory).Path }
}
if ($PackagedAssetsOnly) {
    $argsForScenario.Fresh = $false
    $argsForScenario.PackagedAssetsOnly = $true
    $argsForScenario.RequiredMmcCount = $RequiredMmcCount
    $manifest.packaged_assets_only = $true
    $manifest.required_mmc_count = $RequiredMmcCount
    $manifest.declared_mods = @(Get-DeclaredPackagedMods $argsForScenario.ModsDirectory $RequiredMmcCount)
}
if ($BotExe) {
    $manifest.bot = Get-Artifact $BotExe
    $argsForScenario.BotExe = $manifest.bot.path
}
if ($HarnessExe) { $manifest.harness = Get-Artifact $HarnessExe }
$oldTickStats = $env:MODDEDMC_TICK_STATS
$oldBotBench = $env:MODDEDMC_BOT_BENCH
$oldBotFlags = $env:MODDEDMC_BOT_COMPANION_FLAGS
try {
    $env:MODDEDMC_TICK_STATS = if ($PerTick) { '1' } else { '100' }
    if (-not $vanilla) { $manifest.tick_report_interval = [int]$env:MODDEDMC_TICK_STATS }
    $env:MODDEDMC_BOT_BENCH = '1'
    $effectiveFlags = if ($Companion) {
        [uint32]131071
    } elseif ($env:MODDEDMC_BOT_COMPANION_FLAGS) {
        [uint32]$env:MODDEDMC_BOT_COMPANION_FLAGS
    } else {
        [uint32]81409
    }
    if ($Uncompressed) {
        $effectiveFlags = [uint32]($effectiveFlags -band (-bnot 2048))
        $env:MODDEDMC_BOT_COMPANION_FLAGS = [string]$effectiveFlags
    } elseif ($Companion) {
        $env:MODDEDMC_BOT_COMPANION_FLAGS = [string]$effectiveFlags
    }
    if ($BotExe) {
        $manifest.bot_companion_flags = $effectiveFlags
    }
    $packagedReceiptLines = @()
    if ($PackagedAssetsOnly) {
        $packagedReceiptLines = @(& (Join-Path $PSScriptRoot 'scenario.ps1') @argsForScenario 6>&1 | ForEach-Object {
            $line = "$_"
            Write-Host $line
            if ($line.StartsWith('[scenario] packaged-assets-only:', [StringComparison]::Ordinal)) { $line }
        })
    } else {
        & (Join-Path $PSScriptRoot 'scenario.ps1') @argsForScenario
    }
    if ($LASTEXITCODE -ne 0) {
        $log = Join-Path $directory 'scenario.log'
        if ((Test-Path -LiteralPath $log) -and
                (Select-String -LiteralPath $log -Pattern '^\[scenario\] Server did not stop within 60 seconds\.$' -Quiet)) {
            throw "The server did not stop within 60 seconds. See $directory"
        }
        throw "Scenario failed. See $directory"
    }
    if ($PackagedAssetsOnly) {
        $manifest.packaged_asset_receipt = Get-VerifiedPackagedReceipt $packagedReceiptLines (Join-Path $directory 'scenario.log') $manifest.declared_mods
        $packagedLogVerified = $true
    }
} finally {
    $env:MODDEDMC_TICK_STATS = $oldTickStats
    $env:MODDEDMC_BOT_BENCH = $oldBotBench
    $env:MODDEDMC_BOT_COMPANION_FLAGS = $oldBotFlags
    if (-not $PackagedAssetsOnly -or $packagedLogVerified) {
        if ($PackagedAssetsOnly) {
            # Inspect the final set before hashing; a redirected package or
            # directory must not cause this wrapper to follow it.
            $manifest.mods = @(Get-DeclaredPackagedMods (Join-Path $directory 'mods') $RequiredMmcCount)
        } else {
            $manifest.mods = @(Get-ChildItem -LiteralPath (Join-Path $directory 'mods') -File -Filter '*.mmc' -ErrorAction SilentlyContinue | Sort-Object Name | ForEach-Object { Get-Artifact $_.FullName })
        }
        $manifest.datapacks = @(Get-ChildItem -LiteralPath (Join-Path $directory 'world/datapacks') -File -Recurse -ErrorAction SilentlyContinue | Sort-Object FullName | ForEach-Object { Get-Artifact $_.FullName })
        if ($PackagedAssetsOnly) {
            Assert-PackagedModSet $manifest.declared_mods $manifest.mods
            # The scenario child explicitly rejects local fallback; do not
            # discover, open or hash any inherited original release JAR here.
            $manifest.asset_jars = @()
        } else {
            $manifest.asset_jars = @($env:MODDEDMC_ASSET_JARS -split [IO.Path]::PathSeparator | Where-Object { $_ } | ForEach-Object { Get-Artifact $_ })
        }
        Save-Json (Join-Path $directory 'inputs.json') $manifest
    }
}

$lines = Get-Content -LiteralPath (Join-Path $directory 'scenario.log')
if ($lines -match '^\[bot\] error:') { throw "A bot reported an error. See $directory" }
$samples = @(Get-Content -LiteralPath (Join-Path $directory 'measurements.jsonl') | ForEach-Object { $_ | ConvertFrom-Json })
$boots = @($samples | Where-Object event -eq 'ready')
if ($PackagedAssetsOnly -and $boots.Count -ne $manifest.packaged_asset_receipt.boots) {
    throw 'Packaged-only receipt does not match the measured native boot count'
}
$loadedMods = @($lines | ForEach-Object { if ($_ -match 'moddedmc: loaded (\d+) mods in ') { [int]$Matches[1] } })
if ($manifest.mods.Count -gt 0 -and (!$boots.Count -or $loadedMods.Count -ne $boots.Count -or
        @($loadedMods | Where-Object { $_ -ne $manifest.mods.Count }).Count)) {
    $failed = @($lines | ForEach-Object { if ($_ -match 'moddedmc: ([a-z0-9_.-]+) failed to register') { $Matches[1] } } | Sort-Object -Unique)
    $reason = if ($failed) { " Registration failed for $($failed -join ', ')." }
    throw "Expected every staged mod to load ($($manifest.mods.Count) archives, reports: $($loadedMods -join ', ')).$reason See $directory"
}
$clock = @($lines | ForEach-Object { if ($_ -match 'The game time is (\d+) tick') { [long]$Matches[1] } })
$joins = @($lines | ForEach-Object { if ($_ -match '^\[bot\] join (\{.*\})$') { $Matches[1] | ConvertFrom-Json } })
$packetNames = @{}
if ($joins) {
    $packetData = Get-Content -LiteralPath (Join-Path $root 'engine/pumpkin/assets/packets.json') -Raw | ConvertFrom-Json
    foreach ($packet in $packetData.clientbound.play.PSObject.Properties) { $packetNames[[int]$packet.Value] = $packet.Name }
}
$traffic = @(Get-Traffic $lines $packetNames)
if ($botSteps -and -not $joins) { throw "Bot join measurements are missing. Build the current moddedmc-bot. See $directory" }
if ((Select-String -LiteralPath $Scenario -Pattern '^\s*bot bytes\s*$' -Quiet) -and -not $traffic) {
    throw "Bot traffic measurements are missing. See $directory"
}
$world = Join-Path $directory 'world'
$storage = Get-Storage $world
if ($HarnessExe) {
    $inspection = & $manifest.harness.path world-metrics $world
    if ($LASTEXITCODE -ne 0) { throw "Region inspection failed. See $world" }
    $storage.region_inspection = $inspection | ConvertFrom-Json
}
$summary = [ordered]@{
    inputs = $manifest; boots = $boots; joins = $joins
    loaded_mod_counts = $loadedMods
    peak_rss_bytes = ($samples | Where-Object { $null -ne $_.peak_rss_bytes } | Measure-Object peak_rss_bytes -Maximum).Maximum
    timers = @($samples | Where-Object event -eq 'timer' | ForEach-Object {
        if ($_.name -match '^generate-(\d+)-chunks$') {
            $_ | Add-Member -NotePropertyName chunks_per_second -NotePropertyValue ([int]$Matches[1] / $_.seconds)
        }
        $_
    })
    windows = @(Get-WindowSummaries $samples $clock); tick_windows = @(Get-TickWindows $lines $vanilla); traffic = $traffic
    loaded_chunk_samples = @($lines | ForEach-Object {
        if ($_ -match 'host-stats .* loaded_chunks=(\d+)') { [int]$Matches[1] }
    })
    allocation_windows = @($lines | ForEach-Object {
        if ($_ -match 'alloc-stats ticks=(\d+) requests=(\d+) requested_bytes=(\d+) live_bytes=(\d+)') {
            @{ ticks = [int]$Matches[1]; allocations_per_tick = [long]$Matches[2] / [int]$Matches[1]; requested_bytes = [long]$Matches[3]; live_bytes = [long]$Matches[4] }
        }
    })
    allocation_stages = @($lines | ForEach-Object {
        if ($_ -match 'alloc-stage name=([\w-]+) live_bytes=(\d+)') {
            @{ name = $Matches[1]; live_bytes = [long]$Matches[2] }
        }
    })
    storage = $storage
    probes = [ordered]@{}
}
foreach ($line in $lines) { if ($line -match '^\[probe\] ([\w-]+)=(\d+)$') { $summary.probes[$Matches[1]] = [long]$Matches[2] } }
Save-Json (Join-Path $directory 'summary.json') $summary
if ($PackagedAssetsOnly) { $packagedReceiptVerified = $true }
Remove-RunWorld
Write-Output (Join-Path $directory 'summary.json')
