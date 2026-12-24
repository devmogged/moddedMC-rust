# Runs a console scenario against the built server and checks the log.
#   scripts\scenario.ps1 -Scenario tests\scenarios\m1-counter.txt [-RunDir run\m1] [-Fresh] [-Keep] [-Port 25565] [-Seed <long>]
# Parallel runs need distinct run directories and ports, including each resource pack listener at -Port + 1.
# A passing run deletes its run dir, because worlds add up fast. A failing run keeps its log but not its world. -Keep leaves everything.
# Scenario lines (blank lines and # comments ignored):
#   mods <path> [...]        copy mods (.mmc, .jar, .dll) into the run dir's mods/ (before the first start)
#                           a same-name .mmc from -ModsDirectory takes precedence
#   datapack <path> <name>   copy an existing fixture directory into world/datapacks before start
#   config-file <path> <dest> copy a fixture under tests/ into config/ before the first start
#   config-update <path> <dest> atomically replace that staged file while the server runs
#   start [frozen]           start the server, optionally freezing pack-dev before its first tick
#   start-crash <boundary>   start with an opt-in host crash injection point
#   recover-crash <boundary> start and require a crash during startup recovery
#   await-crash [seconds]    require the injected process to exit unsuccessfully (default 15s)
#   steps <name>             reuse gameplay steps from tests/fixtures/scenario-steps/<name>.txt
#   cmd <console line>       send a console line
#   wait <seconds>
#   expect <regex>           fail unless a log line since the previous expect/start matches
#   expect-all <regex> && <regex>  require each pattern in the same log window, in any order
#   await [seconds] <regex>  wait for acknowledgement; default 5s when no timeout supplied
#   await-all [seconds] <regex> && <regex>  wait for every pattern in any order
#   await-cmd <seconds> <regex> && <query>  retry a read-only console query until acknowledged
#   reject <regex>           fail if any log line since the previous expect/start matches
#   reject-log <regex>       fail on any match since the first start, including previous boots
#   stop                     send stop and wait for exit
#   crash                    terminate the scenario server without a graceful shutdown
#   botstart <name>          join with moddedmc-bot (its output goes into the log)
#   botselect <name>         switch the active bot when multiple are connected
#   measure <seconds>        log server memory and CPU use over a window
#   probe <name> <query>     record the count an `execute if ...` query reports, so A/B runs compare game state
#   timer-start <name>       start a named elapsed-time measurement in a benchmark
#   timer-stop <name>        record elapsed time for the named measurement
#   bot <step>               send a step to the bot: cmd <command> | use <x> <y> <z> | quit
#   bot expect <assertion>   require a successful bot acknowledgement, even across log windows
#   scripts\scenario.ps1 -SelfTest   test acknowledgement accounting without a server or bot
param(
    [Parameter(Mandatory, ParameterSetName='Scenario')] [string]$Scenario,
    [Parameter(Mandatory, ParameterSetName='SelfTest')] [switch]$SelfTest,
    [string]$RunDir = 'run\scenario',
    [switch]$Fresh,
    [switch]$Keep,
    [int]$Port = 25565,
    [long]$Seed,
    [string]$Exe = $(if ($IsWindows -or $PSVersionTable.PSEdition -eq 'Desktop') { 'engine\target\pack\pack-dev.exe' } else { 'engine/target/pack/pack-dev' }),
    [string]$BotExe = $(if ($IsWindows -or $PSVersionTable.PSEdition -eq 'Desktop') { 'engine\target\pack\moddedmc-bot.exe' } else { 'engine/target/pack/moddedmc-bot' }),
    [string]$ExeArgs = '',  # e.g. the Fabric oracle: -Exe <java> -ExeArgs '-jar fabric-server-launch.jar nogui'
    [switch]$Compression,  # use Java packet compression with a current moddedmc-bot
    [ValidateRange(3, 32)] [int]$ViewDistance = 4,
    [ValidateRange(3, 32)] [int]$SimulationDistance,
    [ValidateRange(1, 1024)] [int]$MaxPlayers,
    [string]$ModsDirectory,
    [switch]$Benchmark,    # save process timings and one-second working-set samples as JSON lines
    [switch]$Vanilla,      # configure a clean vanilla Java server when benchmarking
    [switch]$FailFast,     # stop after the first failed step in an isolated gameplay check
    [switch]$NoCache,       # rerun even if this exact experiment already passed (see Get-ScenarioKey)
    [long]$DefaultSeed,     # deterministic fallback for trials without a fixture seed
    [ValidateRange(3, 32)] [int]$DefaultSimulationDistance,
    [ValidateRange(1, 65535)] [int]$RequiredMmcCount # verify each staged .mmc on every normal boot
)
$ErrorActionPreference = 'Stop'

# The bot prints "[bot] did: <original command>" only when the command succeeds.
# Match every dispatched assertion against the whole log, not the movable console-expect cursor.
# Repeated assertions require distinct acknowledgements; a failed or interrupted assertion has none.
function Get-UnacknowledgedBotExpects([string[]]$Expected, [string[]]$Lines) {
    $pending = [Collections.Generic.List[string]]::new()
    foreach ($command in $Expected) { $pending.Add($command) }
    $prefix = '[bot] did: '
    foreach ($line in $Lines) {
        if ($line.StartsWith($prefix, [StringComparison]::Ordinal)) {
            [void]$pending.Remove($line.Substring($prefix.Length))
        }
    }
    foreach ($command in $pending) { $command }
}

# A synchronous bot prerequisite uses a request-specific receipt, not a regex
# that could match an earlier menu, another bot, or an identical queued assertion.
function ConvertTo-BotAwait([string]$Directive) {
    $match = [regex]::Match($Directive, '^([0-9]+(?:\.[0-9]+)?)\s+(menu-mark|expect\s+\S.*)$')
    if (-not $match.Success) { throw 'bot-await requires seconds and expect <assertion> or menu-mark' }
    $seconds = 0.0
    if (-not [double]::TryParse($match.Groups[1].Value, [Globalization.NumberStyles]::AllowDecimalPoint,
            [Globalization.CultureInfo]::InvariantCulture, [ref]$seconds) -or
            $seconds -le 0 -or $seconds -gt 600) {
        throw 'bot-await requires a timeout greater than 0 and at most 600 seconds'
    }
    $command = $match.Groups[2].Value
    $within = [regex]::Match($command, '^expect\s+(?:inventory|entity|world-mesh|block)-within\s+([0-9]+)\s+\S')
    if ($within.Success) {
        $inner = 0
        if (-not [int]::TryParse($within.Groups[1].Value, [ref]$inner) -or
                $inner -lt 1 -or $inner -gt 120 -or $seconds -lt ($inner + 1)) {
            throw 'bot-await must allow at least one second beyond the inner 1..120 second assertion'
        }
    }
    [pscustomobject]@{ Seconds = $seconds; Command = $command }
}

function Get-BotReceipt([string[]]$Lines, [long]$Id) {
    for ($i = 0; $i -lt $Lines.Count; $i++) {
        if ($Lines[$i] -ceq "[bot] receipt $Id ok") { return [pscustomobject]@{ Success = $true } }
        if ($Lines[$i] -ceq "[bot] receipt $Id error") { return [pscustomobject]@{ Success = $false } }
    }
}

if ($SelfTest) {
    $inventory = 'expect slot 36 minecraft:air 0'
    $riding = 'expect riding ravager'
    $lines = @('[bot] error: expected bot slot 36 air 0, got emerald 4',
        '[bot] expect inventory ok slot 36', "[bot] did: $inventory",
        '[bot] error: no matching dialog label', 'Saved the game')
    $missing = @(Get-UnacknowledgedBotExpects @($inventory, $inventory, $riding) $lines)
    if ($missing.Count -ne 2 -or $missing[0] -cne $inventory -or $missing[1] -cne $riding) {
        throw 'bot expect self-test: failed, repeated or missing assertion was accepted'
    }
    $missing = @(Get-UnacknowledgedBotExpects @($inventory, $riding) ($lines + "[bot] did: $riding"))
    if ($missing.Count -ne 0) { throw 'bot expect self-test: successful assertions were rejected' }
    $request = ConvertTo-BotAwait '12 expect inventory-within 10 menu-next 90'
    if ($request.Seconds -ne 12 -or $request.Command -cne 'expect inventory-within 10 menu-next 90') {
        throw 'bot-await self-test: replaced a real assertion'
    }
    if ((ConvertTo-BotAwait '2.5 menu-mark').Command -cne 'menu-mark') {
        throw 'bot-await self-test: rejected a valid marker'
    }
    foreach ($invalid in @('0 menu-mark', '601 menu-mark', '2 inventory-click 44 left',
            '8 expect inventory-within 8 menu-next 90', '2 menu-mark extra', '2 expect')) {
        $refused = $false
        try { $null = ConvertTo-BotAwait $invalid } catch { $refused = $true }
        if (-not $refused) { throw "bot-await self-test: accepted $invalid" }
    }
    if ($null -ne (Get-BotReceipt @('[bot] receipt 11 ok', '[bot] receipt 12 okay',
            '[bot] did: expect inventory-within 10 menu-next 90') 12)) {
        throw 'bot-await self-test: stale or similar acknowledgement accepted'
    }
    $receipt = Get-BotReceipt @('[bot] receipt 11 ok', '[bot] receipt 12 error', '[bot] receipt 12 ok') 12
    if ($null -eq $receipt -or $receipt.Success) { throw 'bot-await self-test: ignored exact failure' }
    $receipt = Get-BotReceipt @('[bot] receipt 11 ok', '[bot] receipt 12 ok') 12
    if ($null -eq $receipt -or -not $receipt.Success) { throw 'bot-await self-test: ignored exact success' }
    Write-Host 'bot expect self-test passed'
    Write-Host 'bot receipt self-tests passed'
    exit 0
}

if ($Vanilla -and (-not $Benchmark -or -not $Fresh -or $ModsDirectory)) {
    throw '-Vanilla requires -Benchmark and -Fresh with no mods directory'
}
if ($Vanilla -and -not $SimulationDistance) { throw '-Vanilla requires -SimulationDistance' }

$root = Split-Path $PSScriptRoot -Parent
$sep = [IO.Path]::DirectorySeparatorChar
$script:scenarioPath = if ([IO.Path]::IsPathRooted($Scenario)) {
    [IO.Path]::GetFullPath($Scenario)
} else {
    [IO.Path]::GetFullPath((Join-Path $root $Scenario))
}
$script:scenarioDirectory = Split-Path $script:scenarioPath -Parent
# Resolve the world before computing the cache key. An explicit -Seed wins
# over coordinate-based fixtures, which in turn win over the trial default.
$hasSeed = $PSBoundParameters.ContainsKey('Seed')
if (-not $Vanilla) {
    $inHeader = $true
    foreach ($header in Get-Content -LiteralPath $script:scenarioPath) {
        if ($header -notmatch '^\s*#') {
            if ($header.Trim()) { $inHeader = $false }
            continue
        }
        if (-not $hasSeed -and $header -match '\s-Seed\s+(-?\d+)\b') {
            $Seed = [long]$Matches[1]
            $hasSeed = $true
        }
        if (-not $inHeader) { continue }
        if (-not $PSBoundParameters.ContainsKey('ViewDistance') -and $header -match '\s-ViewDistance\s+(\d+)\b') {
            $ViewDistance = [int]$Matches[1]
        }
        if (-not $PSBoundParameters.ContainsKey('SimulationDistance') -and $header -match '\s-SimulationDistance\s+(\d+)\b') {
            $SimulationDistance = [int]$Matches[1]
        }
    }
}
if (-not $SimulationDistance -and $PSBoundParameters.ContainsKey('DefaultSimulationDistance')) {
    $SimulationDistance = $DefaultSimulationDistance
}
if (-not $hasSeed -and $PSBoundParameters.ContainsKey('DefaultSeed')) {
    $Seed = $DefaultSeed
    $hasSeed = $true
}
$script:testsRoot = [IO.Path]::GetFullPath((Join-Path $root 'tests')).TrimEnd($sep) + $sep
$RunDir = [IO.Path]::GetFullPath((Join-Path $root $RunDir))
# The run folder is wiped (-Fresh) and removed on success, so it must stay inside run\.
$runRoot = [IO.Path]::GetFullPath((Join-Path $root 'run')).TrimEnd($sep) + $sep
$pathCmp = if ($IsWindows -or $PSVersionTable.PSEdition -eq 'Desktop') { [StringComparison]::OrdinalIgnoreCase } else { [StringComparison]::Ordinal }
if (-not $RunDir.StartsWith($runRoot, $pathCmp)) { throw "RunDir must be a folder under $runRoot" }
$script:configRoot = [IO.Path]::GetFullPath((Join-Path $RunDir 'config')).TrimEnd($sep) + $sep

# Keep boot, package and fixture declarations in the scenario itself so the
# importer can discover all inputs without executing or expanding a release.
$script:stepFiles = [Collections.Generic.List[string]]::new()
$script:scenarioLines = foreach ($line in Get-Content -LiteralPath $script:scenarioPath -Encoding UTF8) {
    if ($line.Trim() -notmatch '^steps(?:\s|$)') { $line; continue }
    if ($line.Trim() -cnotmatch '^steps\s+([a-z][a-z0-9_-]{0,79})$') { throw "Invalid steps directive: $line" }
    $file = Join-Path $script:testsRoot "fixtures/scenario-steps/$($Matches[1]).txt"
    $item = Get-Item -LiteralPath $file -ErrorAction Stop
    if ($item.PSIsContainer -or ($item.Attributes -band [IO.FileAttributes]::ReparsePoint)) {
        throw "Expected a regular steps file: $file"
    }
    $script:stepFiles.Add($file)
    foreach ($step in Get-Content -LiteralPath $file -Encoding UTF8) {
        if ($step.Trim() -notmatch '^(?:#|$|(?:cmd|wait|expect|expect-all|await|await-all|await-cmd|reject|reject-log|botstart|botselect|bot|bot-await)(?:\s|$))') {
            throw "Invalid gameplay step in $file - $step"
        }
        $step
    }
}

# Reject malformed barriers before staging files, clearing a world, or starting a server.
foreach ($raw in $script:scenarioLines) {
    $line = $raw.Trim()
    if ($line -match '^bot-await(?:\s|$)') {
        $verb, $arg = $line -split '\s+', 2
        $null = ConvertTo-BotAwait $arg
    } elseif ($line -match '^bot\s+receipt(?:\s|$)') {
        throw 'raw bot receipt envelopes are reserved for bot-await'
    }
}

function Resolve-ScenarioFixture([string]$Path) {
    if ([IO.Path]::IsPathRooted($Path)) { throw "config-file source must be relative to the scenario: $Path" }
    $candidate = [IO.Path]::GetFullPath((Join-Path $script:scenarioDirectory $Path))
    if (-not $candidate.StartsWith($script:testsRoot, $pathCmp)) {
        throw "config-file source must resolve under tests/: $Path"
    }
    if (-not (Test-Path -LiteralPath $candidate -PathType Leaf)) { throw "config-file fixture not found: $Path" }
    $candidate
}

function Resolve-ConfigDestination([string]$Path) {
    if ($Path -notmatch '^[A-Za-z0-9_-][A-Za-z0-9_.-]*(/[A-Za-z0-9_-][A-Za-z0-9_.-]*)*$') {
        throw "config-file destination must be a relative slash-separated path: $Path"
    }
    $candidate = [IO.Path]::GetFullPath((Join-Path $script:configRoot $Path))
    if (-not $candidate.StartsWith($script:configRoot, $pathCmp)) {
        throw "config-file destination escapes config/: $Path"
    }
    $candidate
}

$newRunDir = -not (Test-Path -LiteralPath $RunDir)
$startsEmpty = $Fresh -or -not (Get-ChildItem $RunDir -Force -ErrorAction SilentlyContinue | Where-Object Name -ne 'mods')
if ($Fresh -and (Test-Path $RunDir)) { Get-ChildItem $RunDir | Remove-Item -Recurse -Force }
$modsPath = Join-Path $RunDir 'mods'
New-Item -ItemType Directory -Force $modsPath | Out-Null
$nameComparer = if ($pathCmp -eq [StringComparison]::OrdinalIgnoreCase) { [StringComparer]::OrdinalIgnoreCase } else { [StringComparer]::Ordinal }
$explicitArchives = [Collections.Generic.HashSet[string]]::new($nameComparer)
if ($ModsDirectory) {
    $archives = @(Get-ChildItem -LiteralPath $ModsDirectory -File -Filter '*.mmc')
    if (-not $archives) { throw "No .mmc archives in $ModsDirectory" }
    foreach ($archive in $archives) {
        Copy-Item -LiteralPath $archive.FullName -Destination $modsPath -Force
        [void]$explicitArchives.Add($archive.Name)
    }
}

function Get-StagedModFiles {
    Get-ChildItem -LiteralPath $modsPath -File | Where-Object { $_.Extension -in '.mmc', '.jar', '.dll' } | Sort-Object Name
}
[Console]::InputEncoding = [Text.UTF8Encoding]::new($false)
# A worktree's cache/ has no release jars, so point the host at the main checkout's (#59).
$mainCache = Join-Path (Split-Path (git -C $root rev-parse --path-format=absolute --git-common-dir) -Parent) 'cache'
if (-not $env:MODDEDMC_ASSET_JARS) {
    $jars = @(Get-ChildItem $mainCache -Filter '*.jar' -File -ErrorAction SilentlyContinue | ForEach-Object FullName)
    if ($jars) { $env:MODDEDMC_ASSET_JARS = $jars -join [IO.Path]::PathSeparator }
}

# A passing run is remembered under a hash of everything it read: binaries, the scenario, the mods and
# datapacks it copies, the checkout's tree and uncommitted changes. Agents reran unchanged experiments
# about 180 times in one night; an identical rerun now returns the earlier pass. Only runs that start
# from an empty run dir are cached, since a kept world is an input this key does not cover.
function Get-ScenarioKey {
    $sha = [Security.Cryptography.SHA256]::Create()
    $parts = [Collections.Generic.List[string]]::new()
    $fileHash = { param($p) if (Test-Path -LiteralPath $p -PathType Leaf) { (Get-FileHash -LiteralPath $p -Algorithm SHA256).Hash } else { 'missing' } }
    $repoPath = { param($p) if ([IO.Path]::IsPathRooted($p)) { $p } else { Join-Path $root $p } }
    $parts.Add("exe $(& $fileHash (& $repoPath $Exe)) $ExeArgs seed $hasSeed $Seed")
    $parts.Add("bot $(& $fileHash (& $repoPath $BotExe))")
    if ($Compression) { $parts.Add('Java packet compression enabled') }
    if ($ViewDistance -ne 4 -or $SimulationDistance) { $parts.Add("distance $ViewDistance $SimulationDistance") }
    if ($MaxPlayers) { $parts.Add("max players $MaxPlayers") }
    if ($RequiredMmcCount) { $parts.Add("required mmc count $RequiredMmcCount") }
    foreach ($archive in Get-StagedModFiles) {
        $parts.Add("staged $($archive.Name) $(& $fileHash $archive.FullName) explicit $($explicitArchives.Contains($archive.Name))")
    }
    $parts.Add("scenario $(& $fileHash $script:scenarioPath)")
    foreach ($file in $script:stepFiles) {
        $parts.Add("steps $file $(& $fileHash $file)")
    }
    foreach ($line in $script:scenarioLines) {
        $words = -split $line
        if ($words.Count -lt 2) { continue }
        if ($words[0] -in 'config-file', 'config-update') {
            if ($words.Count -ne 3) { throw "$($words[0]) requires a fixture path and destination" }
            $fixture = Resolve-ScenarioFixture $words[1]
            $parts.Add("$($words[0]) $($words[2]) $(& $fileHash $fixture)")
            continue
        }
        if ($words[0] -notin 'mods', 'datapack') { continue }
        $paths = if ($words[0] -eq 'mods') { $words[1..($words.Count - 1)] } else { @($words[1]) }
        foreach ($path in $paths) {
            foreach ($f in @(Get-ChildItem -Path (Join-Path $root $path) -Recurse -File -ErrorAction SilentlyContinue | Sort-Object FullName)) {
                $parts.Add("$($f.FullName.Substring($root.Length)) $(& $fileHash $f.FullName)")
            }
        }
    }
    $parts.Add("tree $(git -C $root rev-parse 'HEAD^{tree}') dirty $((git -C $root status --porcelain=v1 --untracked-files=all) -join ';') $((git -C $root diff HEAD) -join "`n")")
    # The host tries explicit archives in order, then the cache directories above the world.
    # A release update can replace an archive without changing its path.
    $parts.Add("scenario-v2 jars $env:MODDEDMC_ASSET_JARS")
    if ($env:MODDEDMC_ASSET_JARS) {
        foreach ($jar in $env:MODDEDMC_ASSET_JARS.Split([IO.Path]::PathSeparator)) {
            if ($jar) {
                $source = if ([IO.Path]::IsPathRooted($jar)) { $jar } else { Join-Path $RunDir $jar }
                $parts.Add("asset $(& $fileHash $source)")
            }
        }
    }
    for ($dir = [IO.DirectoryInfo]::new($RunDir); $dir; $dir = $dir.Parent) {
        $folder = Join-Path $dir.FullName 'cache'
        foreach ($jar in @(Get-ChildItem -LiteralPath $folder -Filter '*.jar' -File -ErrorAction SilentlyContinue | Sort-Object Name)) {
            $parts.Add("fallback $($jar.FullName) $(& $fileHash $jar.FullName)")
        }
    }
    -join ($sha.ComputeHash([Text.Encoding]::UTF8.GetBytes($parts -join "`n")) | ForEach-Object { $_.ToString('x2') })
}
$cacheFile = $null
$packageHashes = [Collections.Generic.List[string]]::new()
if ($startsEmpty -and -not $Benchmark -and -not $NoCache -and $env:MMC_SCENARIO_CACHE -ne 'off') {
    $cacheKey = Get-ScenarioKey
    $cacheFile = Join-Path $mainCache "scenario-results\$cacheKey.json"
    if (Test-Path -LiteralPath $cacheFile) {
        $hit = Get-Content -LiteralPath $cacheFile -Raw | ConvertFrom-Json
        if ($hit.key -ceq $cacheKey) {
            Write-Host "[scenario] cached $cacheKey $($hit.passed)"
            foreach ($entry in $hit.packages) { Write-Host $entry }
            Write-Host "all checks passed (cached: identical inputs passed at $($hit.passed), log $($hit.log); -NoCache reruns)" -ForegroundColor Green
            if ($newRunDir -and -not $Keep) { Remove-Item -LiteralPath $RunDir -Recurse -Force }
            exit 0
        }
    }
    Write-Host "[scenario] fresh $cacheKey"
}
function Save-ScenarioPass([string]$LogPath) {
    if (-not $cacheFile) { return }
    New-Item -ItemType Directory -Force (Split-Path $cacheFile) | Out-Null
    @{ key = $cacheKey; passed = (Get-Date).ToUniversalTime().ToString('o'); scenario = $Scenario
       log = $LogPath; packages = $packageHashes.ToArray() } | ConvertTo-Json -Compress |
        Set-Content -LiteralPath $cacheFile -Encoding utf8
}

$script:log = [Collections.Concurrent.ConcurrentQueue[string]]::new()
$script:all = [Collections.Generic.List[string]]::new()
$script:cursor = 0
$script:botReceiptSerial = 0L
$prerequisiteFailed = $false
$script:p = $null
$script:started = $false
$script:configDestinations = [Collections.Generic.HashSet[string]]::new([StringComparer]::OrdinalIgnoreCase)
$failures = 0
$botExpects = [Collections.Generic.List[string]]::new()
$benchmarkPath = Join-Path $RunDir 'measurements.jsonl'

function Get-PeakRssBytes([Diagnostics.Process]$Process) {
    $peak = $Process.PeakWorkingSet64
    if ($peak -gt 0) { return $peak }
    if ($IsLinux) {
        $status = "/proc/$($Process.Id)/status"
        if (Test-Path -LiteralPath $status) {
            foreach ($line in Get-Content -LiteralPath $status -ErrorAction SilentlyContinue) {
                if ($line -match '^VmHWM:\s+(\d+)\s+kB') { return [long]$Matches[1] * 1024 }
            }
        }
    }
    return $Process.WorkingSet64
}

# Linux only: splits resident memory into anonymous (heap, stacks) and file-backed (binary, mods).
function Get-RssSplit([Diagnostics.Process]$Process) {
    $rollup = "/proc/$($Process.Id)/smaps_rollup"
    if (-not $IsLinux -or -not (Test-Path -LiteralPath $rollup)) { return @{} }
    $kb = @{}
    foreach ($line in Get-Content -LiteralPath $rollup -ErrorAction SilentlyContinue) {
        if ($line -match '^(Rss|Anonymous):\s+(\d+)\s+kB') { $kb[$Matches[1]] = [long]$Matches[2] }
    }
    if ($kb.Count -ne 2) { return @{} }
    @{ anon_bytes = $kb.Anonymous * 1024; file_bytes = ($kb.Rss - $kb.Anonymous) * 1024 }
}

function Write-Measurement($record) {
    if ($Benchmark) {
        [IO.File]::AppendAllText($benchmarkPath, (($record | ConvertTo-Json -Compress) + "`n"))
    }
}

function Drain-NewLines {
    $line = $null
    while ($script:log.TryDequeue([ref]$line)) { $script:all.Add(($line -replace '\x1b\[[0-9;]*m', '')) }
}

function Get-NewLines {
    Drain-NewLines
    $script:all.GetRange($script:cursor, $script:all.Count - $script:cursor)
}

function Write-FailedGoalState([string]$Query) {
    # A failed distance check alone cannot distinguish a missing goal from a stuck navigator.
    if ($Vanilla -or $Benchmark -or $script:p.HasExited) { return }
    $species = [regex]::Match($Query, '(?:moddedmc:\{mob:"|(?:\[|,)type=|moddedmc goals )((?!minecraft:)[a-z0-9_.-]+:[a-z0-9_./-]+)(?=["\],\s]|$)')
    if (-not $species.Success) { return }
    $kind = $species.Groups[1].Value
    $first = $script:all.Count
    try {
        $script:p.StandardInput.WriteLine("moddedmc goals $kind")
        $timer = [Diagnostics.Stopwatch]::StartNew()
        do {
            Start-Sleep -Milliseconds 25
            Get-NewLines | Out-Null
            $lines = $script:all.GetRange($first, $script:all.Count - $first)
            $found = @($lines | Where-Object { $_.Contains("goals $kind ") })
        } while (-not $found.Count -and -not $script:p.HasExited -and $timer.ElapsedMilliseconds -lt 1000)
        foreach ($line in $found | Select-Object -First 3) { Write-Host "  observed: $line" }
    } catch [System.IO.IOException], [System.InvalidOperationException] {
        # If the server exited, preserve the original failure.
    }
}

function Resolve-RepoPath([string]$Path) {
    if ([IO.Path]::IsPathRooted($Path)) { $Path } else { Join-Path $root $Path }
}

if ($Benchmark -and -not ('ScenarioBootObserver' -as [type])) {
    Add-Type -TypeDefinition @'
using System;
using System.Collections.Concurrent;
using System.Diagnostics;
using System.Threading;

public sealed class ScenarioBootObserver {
    private readonly ConcurrentQueue<string> log;
    private long readyAt;

    public ScenarioBootObserver(Process process, ConcurrentQueue<string> log) {
        this.log = log;
        process.OutputDataReceived += Record;
        process.ErrorDataReceived += Record;
    }

    public long ReadyAt { get { return Interlocked.Read(ref readyAt); } }

    private void Record(object sender, DataReceivedEventArgs e) {
        var line = e.Data;
        if (String.IsNullOrEmpty(line)) return;
        if (line.IndexOf("Started server; took", StringComparison.OrdinalIgnoreCase) >= 0 ||
            line.IndexOf("Done (", StringComparison.OrdinalIgnoreCase) >= 0) {
            Interlocked.CompareExchange(ref readyAt, Stopwatch.GetTimestamp(), 0);
        }
        log.Enqueue(line);
    }
}
'@
}

# Check only this boot's lines without moving the scenario's expectation
# cursor: e.g. corpse-history still needs to see its own registration line.
function Assert-LoadedPackages($Archives, $Lines) {
    $pending = [Collections.Generic.HashSet[string]]::new($nameComparer)
    foreach ($file in $Archives) {
        if ($file.Extension -eq '.mmc') { [void]$pending.Add($file.Name) }
    }
    if ($pending.Count -ne $RequiredMmcCount) {
        throw "Expected $RequiredMmcCount staged .mmc packages, found $($pending.Count)"
    }
    $summary = $null
    foreach ($line in $Lines) {
        if ($line -match 'moddedmc: loaded \S+ \S+ from (.+)$') {
            $name = [IO.Path]::GetFileName($Matches[1])
            if (!$pending.Remove($name)) { throw "Unexpected or repeated package: $name" }
        } elseif ($line -match 'moddedmc: loaded (\d+) mods in ') {
            if ($summary -or [int]$Matches[1] -ne $RequiredMmcCount) {
                throw "Expected $RequiredMmcCount loaded mods this boot; observed: $line"
            }
            $summary = $line
        }
    }
    if (!$summary) { throw 'No package load summary this boot' }
    if ($pending.Count) { throw "Missing packages: $($pending -join ', ')" }
    Write-Host "  ok: $summary" -ForegroundColor Green
}

function Start-Server([string]$CrashBoundary = '', [switch]$DuringRecovery, [switch]$Frozen) {
    $archives = @(Get-StagedModFiles)
    foreach ($archive in $archives) {
        $hash = (Get-FileHash -LiteralPath $archive.FullName -Algorithm SHA256).Hash
        $entry = "[mods] SHA256 $hash $($archive.Name)"
        $packageHashes.Add($entry)
        Write-Host $entry
        $script:log.Enqueue($entry)
    }
    $psi = [Diagnostics.ProcessStartInfo]::new((Resolve-RepoPath $Exe), $ExeArgs)
    $psi.WorkingDirectory = $RunDir
    $psi.UseShellExecute = $false
    $psi.RedirectStandardInput = $true
    $psi.RedirectStandardOutput = $true
    $psi.RedirectStandardError = $true
    if ($Frozen) {
        $psi.EnvironmentVariables['MODDEDMC_HARNESS_START_FROZEN'] = '1'
    }
    if ($CrashBoundary) {
        $psi.EnvironmentVariables['MODDEDMC_CRASH_AT'] = $CrashBoundary
    } else {
        $psi.EnvironmentVariables.Remove('MODDEDMC_CRASH_AT')
    }
    $script:p = [Diagnostics.Process]::new()
    $script:p.StartInfo = $psi
    if ($Benchmark) {
        $bootObserver = [ScenarioBootObserver]::new($script:p, $script:log)
    } else {
        $handler = { if ($EventArgs.Data) { $Event.MessageData.Enqueue($EventArgs.Data) } }
        Register-ObjectEvent $script:p OutputDataReceived -Action $handler -MessageData $script:log | Out-Null
        Register-ObjectEvent $script:p ErrorDataReceived -Action $handler -MessageData $script:log | Out-Null
    }
    # Lines left from a previous server must not count as this one being ready.
    Get-NewLines | Out-Null
    # Expectations after a start search from its first line: mods may register before "Started server".
    $first = $script:all.Count
    $script:cursor = $first
    $startedAt = [Diagnostics.Stopwatch]::GetTimestamp()
    if ($CrashBoundary -and [Environment]::OSVersion.Platform -eq [PlatformID]::Win32NT) {
        # Windows normally shows a crash-reporting dialog after abort(). An
        # injected crash must exit unattended. The child inherits the error
        # mode; restore the runner's mode immediately after spawning it.
        if (-not ('ScenarioCrashErrorMode' -as [type])) {
            Add-Type -TypeDefinition @'
using System.Runtime.InteropServices;
public static class ScenarioCrashErrorMode {
    [DllImport("kernel32.dll")]
    public static extern uint GetErrorMode();
    [DllImport("kernel32.dll")]
    public static extern uint SetErrorMode(uint mode);
}
'@
        }
        $previousMode = [ScenarioCrashErrorMode]::GetErrorMode()
        try {
            [void][ScenarioCrashErrorMode]::SetErrorMode($previousMode -bor 0x0002) # SEM_NOGPFAULTERRORBOX
            $script:p.Start() | Out-Null
        } finally {
            [void][ScenarioCrashErrorMode]::SetErrorMode($previousMode)
        }
    } else {
        $script:p.Start() | Out-Null
    }
    $script:p.BeginOutputReadLine(); $script:p.BeginErrorReadLine()
    if ($DuringRecovery) { return }
    $deadline = (Get-Date).AddSeconds(600)  # a new .jar in mods/ is converted on the first start
    while ((Get-Date) -lt $deadline -and -not $script:p.HasExited) {
        Start-Sleep -Milliseconds 100
        $new = @(Get-NewLines)
        for ($i = 0; $i -lt $new.Count; $i++) {
            # Pumpkin, or a vanilla/Fabric server.
            if ($new[$i] -match 'Started server; took|Done \(') {
                if ($RequiredMmcCount) {
                    try { Assert-LoadedPackages $archives $new }
                    catch {
                        # Stop normally and apply the usual failed-world cleanup.
                        Write-Host "  FAIL: $($_.Exception.Message)" -ForegroundColor Red
                        $script:failures++
                        $script:FailFast = $true
                    }
                }
                if ($Benchmark) {
                    $seconds = ($bootObserver.ReadyAt - $startedAt) / [Diagnostics.Stopwatch]::Frequency
                    Write-Measurement @{ event = 'ready'; pid = $script:p.Id; seconds = $seconds }
                }
                $script:cursor = $first
                return
            }
        }
    }
    # Preserve the server's own diagnostic in the importer's first failed step.
    $boot = @(Get-NewLines)
    foreach ($reply in $boot | Where-Object { $_ -match '\b(ERROR|FATAL)\b|panicked at|Failed to bind' } | Select-Object -Last 3) {
        Write-Host "  observed: $($reply.Substring(0, [Math]::Min(240, $reply.Length)))"
    }
    throw "server did not start"
}

# Test settings, written before the first start; Pumpkin merges in the remaining defaults.
# Offline mode without encryption lets moddedmc-bot join; telemetry stays off.
# The bot can hold its scripted position in the air when its physics is disabled.
$config = Join-Path $RunDir 'pumpkin.toml'
$compressionSetting = $Compression.IsPresent.ToString().ToLowerInvariant()
if ($Vanilla) {
    $threshold = if ($Compression) { 256 } else { -1 }
    $vanillaMaxPlayers = if ($MaxPlayers) { $MaxPlayers } else { 20 }
    [IO.File]::WriteAllText((Join-Path $RunDir 'eula.txt'), "eula=true`n")
    [IO.File]::WriteAllText((Join-Path $RunDir 'server.properties'), @"
server-ip=127.0.0.1
server-port=$Port
level-seed=$Seed
allow-flight=true
online-mode=false
enable-rcon=false
white-list=false
enforce-whitelist=false
pause-when-empty-seconds=-1
view-distance=$ViewDistance
simulation-distance=$SimulationDistance
network-compression-threshold=$threshold
max-players=$vanillaMaxPlayers
"@)
} elseif (-not (Test-Path $config)) {
    $seedSetting = if ($hasSeed) { "seed = `"$Seed`"`n" } else { '' }
    $simulationSetting = if ($SimulationDistance) { "`nsimulation_distance = $SimulationDistance" } else { '' }
    $playerSetting = if ($MaxPlayers) { "`nmax_players = $MaxPlayers" } else { '' }
    [IO.File]::WriteAllText($config, @"
${seedSetting}allow_flight = true

[telemetry]
enabled = false

[networking.java]
address = "127.0.0.1:$Port"
online_mode = false
encryption = false
view_distance = $ViewDistance$simulationSetting$playerSetting

[networking.java.compression]
enabled = $compressionSetting

[networking.bedrock]
enabled = false
# Disabling the listener alone does not stop the offline fixture's OIDC bootstrap.
online_mode = false

[networking.bedrock.authentication]
enabled = false

# The operator's grant for test mods that keep files in their own data folder.
[plugins]
allowed_permissions = ["fs.read.data", "fs.write.data"]
"@)
} else {
    # A kept run directory may come from a run on another port, and the bot dials -Port.
    $text = [IO.File]::ReadAllText($config)
    $java = [regex]::new('(?ms)(^\[networking\.java\][ \t\r]*$.*?^address\s*=\s*")[^"]*(")')
    if (-not $java.IsMatch($text)) { throw "$config has no [networking.java] address" }
    if ($Compression) {
        $compressionPattern = [regex]::new('(?m)(^\[networking\.java\.compression\][ \t]*\r?\n[^\[]*?^enabled[ \t]*=[ \t]*)false\b')
        $text = $compressionPattern.Replace($text, '${1}true', 1)
    }
    [IO.File]::WriteAllText($config, $java.Replace($text, "`${1}127.0.0.1:$Port`${2}", 1))
}
$script:bot = $null
$bots = @{}
# Keep quit processes available for output draining and final expectation checks.
# The same bot name can refer to a new process after a restart.
$quitBots = [Collections.Generic.HashSet[Diagnostics.Process]]::new()
$timers = @{}

# Cleanup and the log also run when a step throws, so a failed run leaves no processes behind.
try {
    foreach ($raw in $script:scenarioLines) {
        $line = $raw.Trim()
        if (-not $line -or $line.StartsWith('#')) { continue }
        $verb, $arg = $line -split '\s+', 2
        Write-Host "> $line"
        switch ($verb) {
            'mods' {
                if ($Vanilla) { throw 'A vanilla scenario cannot stage mods' }
                foreach ($m in $arg -split '\s+') {
                    # A -ModsDirectory archive replaces the named file, which then need not exist (perf-ab on a fresh VM).
                    $leaf = Split-Path $m -Leaf
                    if ($explicitArchives.Contains($leaf)) {
                        Write-Host "  keeping -ModsDirectory archive $leaf"
                        continue
                    }
                    foreach ($source in Get-Item -Path (Join-Path $root $m) -Force) {
                        if ($explicitArchives.Contains($source.Name)) {
                            Write-Host "  keeping -ModsDirectory archive $($source.Name)"
                            continue
                        }
                        Copy-Item -LiteralPath $source.FullName -Destination $modsPath -Force
                    }
                }
            }
            'datapack' {
                $source, $name = $arg -split '\s+', 2
                if (-not $source -or $name -notmatch '^[a-zA-Z0-9_.-]+$') { throw 'datapack requires a fixture path and simple destination name' }
                $sourcePath = Join-Path $root $source
                if (-not (Test-Path -LiteralPath $sourcePath -PathType Container)) { throw "datapack fixture not found: $source" }
                $destinationRoot = Join-Path $RunDir 'world\datapacks'
                New-Item -ItemType Directory -Force $destinationRoot | Out-Null
                $destination = Join-Path $destinationRoot $name
                if (Test-Path -LiteralPath $destination) { throw "datapack destination already exists: $destination" }
                Copy-Item -LiteralPath $sourcePath -Destination $destination -Recurse
            }
            'config-file' {
                if ($script:started) { throw 'config-file must appear before the first start' }
                $source, $destination = $arg -split '\s+', 2
                if (-not $source -or -not $destination) { throw 'config-file requires a fixture path and destination' }
                if ($script:configDestinations.Count -ge 16) { throw 'a scenario may stage at most 16 config files' }
                $sourcePath = Resolve-ScenarioFixture $source
                $destinationPath = Resolve-ConfigDestination $destination
                if (-not $script:configDestinations.Add($destinationPath)) { throw "config-file destination already staged: $destination" }
                if ((Get-Item -LiteralPath $sourcePath).Length -gt 64MB) { throw "config-file fixture exceeds 64 MiB: $source" }
                New-Item -ItemType Directory -Force (Split-Path $destinationPath -Parent) | Out-Null
                Copy-Item -LiteralPath $sourcePath -Destination $destinationPath -Force
            }
            'config-update' {
                if (-not $script:p -or $script:p.HasExited) { throw 'config-update requires a running server' }
                $source, $destination = $arg -split '\s+', 2
                if (-not $source -or -not $destination) { throw 'config-update requires a fixture path and destination' }
                $sourcePath = Resolve-ScenarioFixture $source
                $destinationPath = Resolve-ConfigDestination $destination
                if (-not $script:configDestinations.Contains($destinationPath)) {
                    throw "config-update destination was not staged: $destination"
                }
                if (-not (Test-Path -LiteralPath $destinationPath -PathType Leaf)) {
                    throw "config-update target is missing: $destination"
                }
                $current = $destinationPath
                while ($current.StartsWith($script:configRoot.TrimEnd($sep), $pathCmp)) {
                    if ((Get-Item -LiteralPath $current -Force).Attributes -band [IO.FileAttributes]::ReparsePoint) {
                        throw "config-update cannot follow a redirected target: $destination"
                    }
                    $current = Split-Path $current -Parent
                }
                $sourceFile = Get-Item -LiteralPath $sourcePath
                if ($sourceFile.Length -gt 64MB) { throw "config-update fixture exceeds 64 MiB: $source" }
                $temporary = "$destinationPath.$([guid]::NewGuid()).staging"
                try {
                    [IO.File]::Copy($sourcePath, $temporary, $false)
                    [IO.File]::Replace($temporary, $destinationPath, [NullString]::Value)
                } finally {
                    [IO.File]::Delete($temporary)
                }
            }
            'start' {
                if ($arg -and $arg -ne 'frozen') { throw "unknown start mode: $arg" }
                if ($Vanilla -and $arg) { throw 'start frozen requires pack-dev' }
                $script:started = $true
                Start-Server -Frozen:($arg -eq 'frozen')
            }
            { $_ -in 'start-crash', 'recover-crash' } {
                if ($arg -notmatch '^(host_before_durable_commit|host_after_durable_commit|player_before_save_replace|host_before_checkpoint_retirement|host_before_drop_entity_persist|host_after_drop_entity_persist|host_after_drop_retirement|host_before_transfer_commit|host_after_transfer_commit|host_before_archive_bucket_commit|host_after_archive_bucket_commit|host_before_transfer_retirement|host_after_passenger_dismount_source)$') {
                    throw "unknown crash boundary: $arg"
                }
                $script:started = $true
                Start-Server $arg -DuringRecovery:($_ -eq 'recover-crash')
            }
            'cmd' { $script:p.StandardInput.WriteLine($arg) }
            'botstart' {
                if ($bots.ContainsKey($arg) -and -not $bots[$arg].HasExited) {
                    throw "bot $arg is already running"
                }
                if ($bots.ContainsKey($arg)) {
                    $bots[$arg].WaitForExit()
                    $null = $quitBots.Remove($bots[$arg])
                }
                $psi = [Diagnostics.ProcessStartInfo]::new((Resolve-RepoPath $BotExe), "127.0.0.1:${Port} $arg")
                $psi.UseShellExecute = $false
                $psi.RedirectStandardInput = $true
                $psi.RedirectStandardOutput = $true
                $psi.RedirectStandardError = $true
                if ($Benchmark -or $ViewDistance -ne 4) { $psi.EnvironmentVariables['MODDEDMC_BOT_VIEW_DISTANCE'] = "$ViewDistance" }
                $script:bot = [Diagnostics.Process]::new()
                $script:bot.StartInfo = $psi
                if ($Benchmark) {
                    # Drain each bot's output on the reader threads, even while PowerShell is
                    # handling another bot. A backed-up pipe can delay a flight acknowledgement.
                    $null = [ScenarioBootObserver]::new($script:bot, $script:log)
                } else {
                    $handler = { if ($EventArgs.Data) { $Event.MessageData.Enqueue($EventArgs.Data) } }
                    Register-ObjectEvent $script:bot OutputDataReceived -Action $handler -MessageData $script:log | Out-Null
                    Register-ObjectEvent $script:bot ErrorDataReceived -Action $handler -MessageData $script:log | Out-Null
                }
                $script:bot.Start() | Out-Null
                $script:bot.BeginOutputReadLine(); $script:bot.BeginErrorReadLine()
                $bots[$arg] = $script:bot
            }
            'botselect' {
                if (-not $bots.ContainsKey($arg)) { throw "unknown bot: $arg" }
                $script:bot = $bots[$arg]
            }
            'bot' {
                $script:bot.StandardInput.WriteLine($arg)
                if ($arg -ceq 'quit') { $null = $quitBots.Add($script:bot) }
                if ($arg -cmatch '^expect(?:\s|$)') { $botExpects.Add($arg) }
            }
            'bot-await' {
                $request = ConvertTo-BotAwait $arg
                if (-not $script:bot -or $script:bot.HasExited) { throw 'bot-await requires a live selected bot' }
                # Each scenario gives every synchronous request a unique receipt across bots
                # and server restarts. Keep the independent console cursor untouched.
                Drain-NewLines
                $scan = $script:all.Count
                $script:botReceiptSerial++
                $id = $script:botReceiptSerial
                if ($request.Command -cmatch '^expect\s') { $botExpects.Add($request.Command) }
                $script:bot.StandardInput.WriteLine("receipt $id $($request.Command)")
                $deadline = [Diagnostics.Stopwatch]::StartNew()
                $receipt = $null
                do {
                    Drain-NewLines
                    $count = $script:all.Count - $scan
                    if ($count -gt 0) {
                        $receipt = Get-BotReceipt ($script:all.GetRange($scan, $count).ToArray()) $id
                        if ($null -ne $receipt) { break }
                        $scan += $count
                    }
                    if ($script:bot.HasExited -or ($script:p -and $script:p.HasExited)) { break }
                    Start-Sleep -Milliseconds 25
                } while ($deadline.Elapsed.TotalSeconds -lt $request.Seconds)
                if ($null -eq $receipt -or -not $receipt.Success) {
                    Write-Host "  FAIL: bot-await $($request.Command)$(if ($null -eq $receipt) { ' (no current receipt)' })" -ForegroundColor Red
                    $failures++
                    $prerequisiteFailed = $true
                } else {
                    Write-Host "  bot receipt $id ok"
                }
            }
            'timer-start' {
                if (-not $Benchmark -or -not $arg -or $timers.ContainsKey($arg)) { throw "Invalid benchmark timer: $arg" }
                $timers[$arg] = [Diagnostics.Stopwatch]::StartNew()
            }
            'timer-stop' {
                if (-not $Benchmark -or -not $arg -or -not $timers.ContainsKey($arg)) { throw "Unknown benchmark timer: $arg" }
                Write-Measurement @{ event = 'timer'; name = $arg; seconds = $timers[$arg].Elapsed.TotalSeconds }
                $timers.Remove($arg)
            }
            'measure' {
                $secs = [double]$arg
                $script:p.Refresh(); $cpu0 = $script:p.TotalProcessorTime
                if ($Benchmark) {
                    if ($secs -le 0) { throw 'measure requires a positive duration' }
                    $window = [Diagnostics.Stopwatch]::StartNew()
                    $script:log.Enqueue('[perf] window start')
                    $script:p.StandardInput.WriteLine('time query gametime')
                    Write-Measurement @{ event = 'window_start'; seconds = $secs }
                    $nextTickQuery = 5
                    do {
                        Start-Sleep -Milliseconds ([int]([Math]::Min(1000, [Math]::Max(1, $secs * 1000 - $window.ElapsedMilliseconds))))
                        $script:p.Refresh()
                        if ($script:p.HasExited) { throw 'server exited during measure' }
                        foreach ($entry in $bots.GetEnumerator()) {
                            if ($entry.Value.HasExited) { throw "bot $($entry.Key) exited during measure" }
                        }
                        $elapsed = $window.Elapsed.TotalSeconds
                        Write-Measurement (@{ event = 'memory'; seconds = $elapsed; rss_bytes = $script:p.WorkingSet64; peak_rss_bytes = (Get-PeakRssBytes $script:p); private_bytes = $script:p.PrivateMemorySize64 } + (Get-RssSplit $script:p))
                        if ($Vanilla -and $elapsed -ge $nextTickQuery) {
                            $script:p.StandardInput.WriteLine('tick query')
                            $nextTickQuery += 5
                        }
                    } while ($elapsed -lt $secs)
                    $script:p.StandardInput.WriteLine('time query gametime')
                    $script:log.Enqueue('[perf] window end')
                    Write-Measurement @{ event = 'window_end'; seconds = $window.Elapsed.TotalSeconds; cpu_seconds = ($script:p.TotalProcessorTime - $cpu0).TotalSeconds }
                } else {
                    Start-Sleep -Milliseconds ([int]($secs * 1000))
                }
                $script:p.Refresh()
                $cpu = 100 * ($script:p.TotalProcessorTime - $cpu0).TotalSeconds / $secs / [Environment]::ProcessorCount
                $line = 'measure rss_mb={0:N1} private_mb={1:N1} cpu_pct={2:N2} window_s={3} cores={4}' -f ($script:p.WorkingSet64 / 1MB), ($script:p.PrivateMemorySize64 / 1MB), $cpu, $secs, [Environment]::ProcessorCount
                $script:log.Enqueue($line)
                Write-Host "  $line"
            }
            'wait' { Start-Sleep -Milliseconds ([int]([double]$arg * 1000)) }
            'probe' {
                $name, $query = $arg -split '\s+', 2
                if ($name -notmatch '^[\w-]+$' -or -not $query) { throw 'probe requires a name and an execute query' }
                # Skip replies still arriving for earlier retried queries.
                $null = Get-NewLines
                Start-Sleep -Milliseconds 300
                $null = Get-NewLines
                $script:cursor = $script:all.Count
                $script:p.StandardInput.WriteLine($query)
                $deadline = [Diagnostics.Stopwatch]::StartNew()
                $value = $null
                do {
                    $new = @(Get-NewLines)
                    for ($i = 0; $i -lt $new.Count -and $null -eq $value; $i++) {
                        if ($new[$i] -match 'Test passed[.,]\s*count:\s*(\d+)') { $value = [long]$Matches[1] }
                        elseif ($new[$i] -match 'Test passed') { $value = 1 }
                        elseif ($new[$i] -match 'Test failed') { $value = 0 }
                        if ($null -ne $value) { $script:cursor += $i + 1 }
                    }
                    if ($null -eq $value) { Start-Sleep -Milliseconds 25 }
                } while ($null -eq $value -and $deadline.Elapsed.TotalSeconds -lt 10)
                if ($null -eq $value) { Write-Host "  FAIL: probe $name got no reply" -ForegroundColor Red; $failures++ }
                else {
                    $script:log.Enqueue("[probe] $name=$value")
                    Write-Host "  probe $name=$value"
                }
            }
            { $_ -in 'expect', 'expect-all', 'await', 'await-all', 'await-cmd' } {
                $waiting = $_ -in 'await', 'await-all', 'await-cmd'
                if ($waiting) {
                    $seconds = 5
                    if ($arg -match '^([0-9]+(?:\.[0-9]+)?)\s+(.+)$') {
                        $seconds = [double]$Matches[1]
                        $arg = $Matches[2]
                    }
                    $probe = $null
                    if ($_ -eq 'await-cmd') {
                        $parts = $arg -split ' && ', 2
                        if ($parts.Count -ne 2) { throw 'await-cmd requires a pattern and query separated by &&' }
                        $arg, $probe = $parts
                    }
                }
                $patterns = if ($_ -in 'expect-all', 'await-all') { $arg -split ' && ' } else { $arg }
                if ($waiting) {
                    $deadline = [Diagnostics.Stopwatch]::StartNew()
                    $nextProbe = 0
                    do {
                        if ($probe -and $deadline.ElapsedMilliseconds -ge $nextProbe) {
                            $script:p.StandardInput.WriteLine($probe)
                            $nextProbe = $deadline.ElapsedMilliseconds + $(if ($Benchmark) { 1000 } else { 250 })
                        }
                        $new = @(Get-NewLines)
                        $ready = $true
                        foreach ($pattern in $patterns) {
                            if (-not ($new -match $pattern)) { $ready = $false; break }
                        }
                        if ($ready) { break }
                        $script:p.Refresh()
                        if ($script:p.HasExited) { break }
                        if ($Benchmark -and ($bots.Values | Where-Object {
                            $_.HasExited -and ($_.ExitCode -ne 0 -or -not $quitBots.Contains($_))
                        })) { throw 'A bot exited before the expected acknowledgement' }
                        Start-Sleep -Milliseconds 25
                    } while ($deadline.Elapsed.TotalSeconds -lt [double]$seconds)
                } else {
                    $new = @(Get-NewLines)
                }
                $consumed = 0
                foreach ($pattern in $patterns) {
                    $i = 0
                    while ($i -lt $new.Count -and $new[$i] -notmatch $pattern) { $i++ }
                    if ($i -lt $new.Count) {
                        Write-Host "  ok: $($new[$i])" -ForegroundColor Green
                        $consumed = [Math]::Max($consumed, $i + 1)
                    } else {
                        if ($FailFast -and $new.Count) {
                            foreach ($reply in @($new | Select-Object -Last 3)) {
                                Write-Host "  observed: $($reply.Substring(0, [Math]::Min(240, $reply.Length)))"
                            }
                        }
                        if ($FailFast -and $verb -eq 'await-cmd') { Write-FailedGoalState $probe }
                        Write-Host "  FAIL: no line matches /$pattern/" -ForegroundColor Red
                        $failures++
                    }
                }
                # Keep later log lines for the next check.
                $script:cursor += $consumed
            }
            { $_ -in 'reject', 'reject-log' } {
                $lines = @(Get-NewLines)
                if ($verb -eq 'reject-log') { $lines = $script:all }
                $hits = @($lines -match $arg)
                if ($hits.Count) { Write-Host "  FAIL: $($hits[0])" -ForegroundColor Red; $failures++ }
                else { Write-Host "  ok: none" -ForegroundColor Green }
            }
            { $_ -in 'crash', 'await-crash' } {
                if (-not $script:p) { throw 'no scenario server' }
                $exitSeconds = 15
                if ($_ -eq 'await-crash' -and $arg) {
                    if (-not [int]::TryParse($arg, [ref]$exitSeconds) -or $exitSeconds -lt 1 -or $exitSeconds -gt 300) {
                        throw 'await-crash timeout must be an integer from 1 to 300 seconds'
                    }
                }
                if ($_ -eq 'crash') {
                    if ($script:p.HasExited) { throw 'cannot crash a stopped server' }
                    $script:p.Kill()
                }
                if (-not $script:p.WaitForExit($exitSeconds * 1000)) { throw 'crashed server did not exit' }
                $script:p.WaitForExit() # drain asynchronous output, including the injection marker
                if ($_ -eq 'await-crash' -and $script:p.ExitCode -eq 0) { throw 'server exited normally instead of crashing' }
                Write-Host "  server exited with $($script:p.ExitCode)"
                foreach ($bot in $bots.Values) {
                    if (-not $bot.HasExited) { $bot.Kill() }
                    if (-not $bot.WaitForExit(10000)) { throw 'disconnected bot did not exit' }
                    $bot.WaitForExit() # drain asynchronous output before dropping the bot
                }
                $bots.Clear()
                $quitBots.Clear()
                $script:bot = $null
                Get-NewLines | Out-Null
            }
            'stop' {
                $script:p.Refresh()
                Write-Measurement @{ event = 'stop'; peak_rss_bytes = (Get-PeakRssBytes $script:p) }
                $script:p.StandardInput.WriteLine('stop')
                if (-not $script:p.WaitForExit(60000)) {
                    $script:log.Enqueue('[scenario] Server did not stop within 60 seconds.')
                    $script:p.Kill()
                    Write-Host '  FAIL: did not stop' -ForegroundColor Red
                    $failures++
                }
                else {
                    $script:p.WaitForExit() # drain asynchronous process output before stamping the receipt
                    Get-NewLines | Out-Null
                    $exitCode = $script:p.ExitCode
                    $script:log.Enqueue("[scenario] normal-stop exit-code=$exitCode")
                    if ($exitCode -ne 0) { Write-Host "  FAIL: server exited with $exitCode" -ForegroundColor Red; $failures++ }
                }
                Start-Sleep -Milliseconds 300
                Get-NewLines | Out-Null
            }
            default { throw "unknown scenario verb: $verb" }
        }
        if (($FailFast -or $prerequisiteFailed) -and $failures) {
            if ($script:p -and -not $script:p.HasExited) {
                $script:p.StandardInput.WriteLine('stop')
                $null = $script:p.WaitForExit(10000)
            }
            break
        }
    }
    if ($timers.Count) { throw "Unfinished benchmark timers: $($timers.Keys -join ', ')" }
} finally {
    foreach ($bot in $bots.Values) {
        if (-not $bot.HasExited) {
            # Let queued assertions finish and flush before checking the log.
            try { $bot.StandardInput.Close() } catch { if (-not $bot.HasExited) { throw } }
            if (-not $bot.WaitForExit(5000)) { $bot.Kill() }
        }
        $bot.WaitForExit()
    }
    if ($script:p -and -not $script:p.HasExited) { $script:p.Kill() }
    Get-NewLines | Out-Null
    $script:all | Set-Content -Encoding utf8 (Join-Path $RunDir 'scenario.log')
}
if ($RequiredMmcCount) {
    # Lazy registration may fail after the host logged the aggregate load count.
    foreach ($line in ($script:all -match 'moddedmc: \S+(: registration failed| failed to register)')) {
        Write-Host "  FAIL: $line" -ForegroundColor Red
        $failures++
    }
}
foreach ($command in (Get-UnacknowledgedBotExpects $botExpects.ToArray() $script:all.ToArray())) {
    Write-Host "  FAIL: bot $command (no successful acknowledgement)" -ForegroundColor Red
    $failures++
}
if ($failures) {
    $world = Join-Path $RunDir 'world'
    if (-not $Keep -and (Test-Path -LiteralPath $world)) { Remove-Item -LiteralPath $world -Recurse -Force }
    Write-Host "$failures check(s) failed; log: $RunDir\scenario.log$(if (-not $Keep) { ' (world removed; pass -Keep to keep it)' })" -ForegroundColor Red
    exit 1
}
if ($Keep) { Save-ScenarioPass "$RunDir\scenario.log"; Write-Host "all checks passed; log: $RunDir\scenario.log" -ForegroundColor Green; exit 0 }
Save-ScenarioPass '(run dir removed after passing)'
Remove-Item -Recurse -Force $RunDir
Write-Host "all checks passed; removed $RunDir (pass -Keep to keep it)" -ForegroundColor Green
