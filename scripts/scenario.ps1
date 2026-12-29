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
    [ValidateRange(1, 65535)] [int]$RequiredMmcCount, # verify each staged .mmc on every normal boot
    [Parameter(ParameterSetName='Scenario')] [switch]$PackagedAssetsOnly # fresh native-only receipt; no local asset JAR fallback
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

# Only an explicitly quitting client may delay a reconnect. Never wait on (or replace)
# another still-running client with the same name.
function Wait-PreviousBot([Diagnostics.Process]$Prior, [bool]$RequestedQuit, [string]$Name, [int]$TimeoutMs = 10000) {
    if (-not $Prior.HasExited) {
        if (-not $RequestedQuit) { throw "bot $Name is already running" }
        if (-not $Prior.WaitForExit($TimeoutMs)) { throw "bot $Name did not exit after quit" }
    }
    $Prior.WaitForExit() # drain asynchronous output before reusing the client name
    if ($RequestedQuit -and $Prior.ExitCode -ne 0) {
        throw "bot $Name exited with code $($Prior.ExitCode) after quit"
    }
}

# The successful console transcript only prints selected expectations. Verify the
# actual retained raw log, including unselected startup and shutdown messages.
# Do not read any reported asset path or print it in the receipt.
function Get-PackagedAssetReceipt(
    [string]$LogPath,
    [ValidateRange(1, 1024)] [int]$ExpectedBoots,
    [ValidateRange(1, 67108864)] [int]$MaxBytes = 67108864
) {
    $item = Get-Item -LiteralPath $LogPath -ErrorAction Stop
    if ($item.PSIsContainer -or ($item.Attributes -band [IO.FileAttributes]::ReparsePoint)) {
        throw 'Expected a regular raw scenario log'
    }
    $stream = [IO.File]::Open($LogPath, [IO.FileMode]::Open, [IO.FileAccess]::Read, [IO.FileShare]::Read)
    try {
        $size = $stream.Length
        if ($size -le 0 -or $size -gt $MaxBytes) { throw 'Raw scenario log size is outside the receipt bound' }
        $bytes = [byte[]]::new([int]$size)
        $read = 0
        while ($read -lt $bytes.Length) {
            $n = $stream.Read($bytes, $read, $bytes.Length - $read)
            if ($n -le 0) { throw 'Raw scenario log was truncated' }
            $read += $n
        }
        if ($stream.ReadByte() -ne -1) { throw 'Raw scenario log grew during receipt' }
    } finally { $stream.Dispose() }

    $text = ([Text.UTF8Encoding]::new($false, $true)).GetString($bytes)
    if ($text.Length -and $text[0] -eq [char]0xFEFF) { $text = $text.Substring(1) }
    $reader = [IO.StringReader]::new($text)
    $boots = 0
    $state = 0 # closed -> configured -> ready -> normal stop
    # Native d067 storage diagnostics, not generic packet/socket flush errors.
    # A normal exit receipt alone does not prove all writes succeeded.
    $storageFailure = ('Failed to save|Failed flushing (?:chunk data|entity data|due regions)' +
        '|Failed syncing idle regions|Failed writing Chunk to disk|Failed writing region file' +
        '|Failed to join map save task(?::| during shutdown:)')
    try {
        while ($null -ne ($line = $reader.ReadLine())) {
            $ignoreCase = [StringComparison]::OrdinalIgnoreCase
            # The pinned host has exactly one "using local" message. Match
            # its prefix too, so a line break inside a path cannot hide admission.
            if ($line.IndexOf('moddedmc: cannot read local asset JAR', $ignoreCase) -ge 0 -or
                $line.IndexOf('moddedmc: using local ', $ignoreCase) -ge 0) {
                throw 'Local asset JAR admission or failure reported in raw scenario log'
            }
            if ($line -cmatch $storageFailure) {
                throw 'Native storage failure reported in raw packaged-only scenario log'
            }
            if ($line.StartsWith('[scenario] packaged-assets-only=', [StringComparison]::Ordinal)) {
                $boots++
                if ($state -ne 0 -or $boots -gt $ExpectedBoots -or
                    $line -cne "[scenario] packaged-assets-only=1 boot=$boots") {
                    throw 'Missing, repeated or invalid packaged-assets-only boot marker'
                }
                $state = 1
            } elseif ($line -cmatch '^(?:\d{2}:\d{2}:\d{2}(?:\.\d+)?\s+INFO\s+)?Started server; took(?:\s|$)') {
                if ($state -ne 1) { throw 'Native readiness without one packaged-assets-only boot marker' }
                $state = 2
            } elseif ($line.StartsWith('[scenario] normal-stop exit-code=', [StringComparison]::Ordinal)) {
                if ($state -ne 2 -or $line -cne '[scenario] normal-stop exit-code=0') {
                    throw 'Packaged-assets-only boot did not have one successful normal stop'
                }
                $state = 0
            }
        }
    } finally { $reader.Dispose() }
    if ($state -ne 0 -or $boots -ne $ExpectedBoots) {
        throw 'Raw scenario log lacks the expected complete packaged-assets-only boots'
    }
    $sha = [Security.Cryptography.SHA256]::Create()
    try { $hash = [BitConverter]::ToString($sha.ComputeHash($bytes)).Replace('-', '') }
    finally { $sha.Dispose() }
    [pscustomobject]@{ Boots = $boots; LogSha256 = $hash }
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
    Write-Host 'bot expect self-test passed'
    exit 0
}

if ($Vanilla -and (-not $Benchmark -or -not $Fresh -or $ModsDirectory)) {
    throw '-Vanilla requires -Benchmark and -Fresh with no mods directory'
}
if ($Vanilla -and -not $SimulationDistance) { throw '-Vanilla requires -SimulationDistance' }
if ($PackagedAssetsOnly -and ($Vanilla -or -not $RequiredMmcCount)) {
    throw '-PackagedAssetsOnly requires a native scenario and -RequiredMmcCount'
}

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
        if ($step.Trim() -notmatch '^(?:#|$|(?:cmd|wait|expect|expect-all|await|await-all|await-cmd|reject|reject-log|botstart|botselect|bot)(?:\s|$))') {
            throw "Invalid gameplay step in $file - $step"
        }
        $step
    }
}

function Resolve-ScenarioFixture([string]$Path) {
    if ([IO.Path]::IsPathRooted($Path)) { throw "config-file source must be relative to the scenario: $Path" }
    $candidate = [IO.Path]::GetFullPath((Join-Path $script:scenarioDirectory $Path))
    if (-not $candidate.StartsWith($script:testsRoot, $pathCmp)) {
        throw "config-file source must resolve under tests/: $Path"
    }
    # The lexical tests-root check above is not a link check. Refuse
    # redirected existing source components before the leaf check or read.
    $separator = [IO.Path]::DirectorySeparatorChar
    $current = $script:testsRoot.TrimEnd($separator)
    $parts = @('') + $candidate.Substring($script:testsRoot.Length).Split($separator)
    foreach ($part in $parts) {
        if ($part) { $current = [IO.Path]::Combine($current, $part) }
        try {
            $attributes = [IO.File]::GetAttributes($current)
        } catch {
            $cause = $_.Exception.GetBaseException()
            if ($cause -is [IO.FileNotFoundException] -or $cause -is [IO.DirectoryNotFoundException]) {
                throw "config-file fixture not found: $Path"
            }
            throw
        }
        if ($attributes -band [IO.FileAttributes]::ReparsePoint) {
            throw "config-file cannot follow a redirected source: $Path"
        }
    }
    if (-not (Test-Path -LiteralPath $candidate -PathType Leaf)) { throw "config-file fixture not found: $Path" }
    $candidate
}

function Resolve-ConfigDestination([string]$Path) {
    if ($Path -notmatch '^[A-Za-z0-9_-][A-Za-z0-9_.-]*(/[A-Za-z0-9_-][A-Za-z0-9_.-]*)*$') {
        throw "config-file destination must be a relative slash-separated path: $Path"
    }
    foreach ($part in $Path.Split('/')) {
        # Match the native portable fixture grammar's additional Win32 rules,
        # before GetFullPath can normalize a nonportable authored component.
        $stem = ($part.Split('.')[0]).ToUpperInvariant()
        if ($part.EndsWith('.', [StringComparison]::Ordinal) -or
            $stem -cmatch '^(?:CON|PRN|AUX|NUL|COM[1-9]|LPT[1-9])$') {
            throw "config-file destination must use portable component names: $Path"
        }
    }
    $candidate = [IO.Path]::GetFullPath((Join-Path $script:configRoot $Path))
    if (-not $candidate.StartsWith($script:configRoot, $pathCmp)) {
        throw "config-file destination escapes config/: $Path"
    }
    $candidate
}

function Add-ScenarioConfigDestination([Collections.Generic.HashSet[string]]$Destinations, [string]$DestinationPath, [string]$Destination) {
    if ($Destinations.Contains($DestinationPath)) { throw "config-file destination already staged: $Destination" }
    # The config destination set deliberately uses OrdinalIgnoreCase on every platform.
    $separator = [string][IO.Path]::DirectorySeparatorChar
    $prefix = $DestinationPath + $separator
    foreach ($existing in $Destinations) {
        if ($DestinationPath.StartsWith(($existing + $separator), [StringComparison]::OrdinalIgnoreCase) -or
            $existing.StartsWith($prefix, [StringComparison]::OrdinalIgnoreCase)) {
            throw "overlapping config-file destinations: $Destination"
        }
    }
    [void]$Destinations.Add($DestinationPath)
}

function Assert-InitialConfigDestination([string]$ConfigRoot, [string]$DestinationPath, [string]$Destination) {
    # Resolve-ConfigDestination has already confined the lexical path and
    # supplied a root ending in the platform separator. Check existing
    # components top-down, including that root, before creating any directory.
    $separator = [IO.Path]::DirectorySeparatorChar
    $current = $ConfigRoot.TrimEnd($separator)
    $parts = @('') + $DestinationPath.Substring($ConfigRoot.Length).Split($separator)
    foreach ($part in $parts) {
        if ($part) { $current = [IO.Path]::Combine($current, $part) }
        try {
            $attributes = [IO.File]::GetAttributes($current)
        } catch {
            $cause = $_.Exception.GetBaseException()
            if ($cause -is [IO.FileNotFoundException] -or $cause -is [IO.DirectoryNotFoundException]) {
                # Ordinary missing paths are allowed; the caller creates them.
                return
            }
            throw
        }
        if ($attributes -band [IO.FileAttributes]::ReparsePoint) {
            throw "config-file cannot follow a redirected target: $Destination"
        }
    }
}

function Set-ScenarioConfig([string]$SourcePath, [string]$DestinationPath, [switch]$Initial) {
    $temporary = "$DestinationPath.$([guid]::NewGuid()).staging"
    try {
        [IO.File]::Copy($SourcePath, $temporary, $false)
        # The capsule stays read-only. The private run copy must allow the next live update.
        $staged = [IO.FileInfo]::new($temporary)
        if ($staged.IsReadOnly) { $staged.IsReadOnly = $false }
        if ($Initial -and -not [IO.File]::Exists($DestinationPath)) {
            [IO.File]::Move($temporary, $DestinationPath)
        } else {
            [IO.File]::Replace($temporary, $DestinationPath, [NullString]::Value)
        }
    } finally {
        [IO.File]::Delete($temporary)
    }
}

$newRunDir = -not (Test-Path -LiteralPath $RunDir)
if ($PackagedAssetsOnly -and -not $newRunDir) { throw '-PackagedAssetsOnly requires a fresh, absent RunDir' }
$declaredBoots = 0
if ($PackagedAssetsOnly) {
    if ($script:scenarioLines -match '^\s*(?:start-crash|recover-crash|await-crash|crash)(?:\s|$)') {
        throw '-PackagedAssetsOnly requires normal starts and stops, not crash steps'
    }
    $declaredBoots = @($script:scenarioLines | Where-Object { $_ -match '^\s*start(?:\s|$)' }).Count
    $declaredStops = @($script:scenarioLines | Where-Object { $_ -match '^\s*stop(?:\s|$)' }).Count
    if ($declaredBoots -lt 1 -or $declaredBoots -gt 1024 -or $declaredBoots -ne $declaredStops) {
        throw '-PackagedAssetsOnly requires 1 to 1024 declared normal start/stop pairs'
    }
}
$startsEmpty = $Fresh -or -not (Get-ChildItem $RunDir -Force -ErrorAction SilentlyContinue | Where-Object Name -ne 'mods')
if (-not $PackagedAssetsOnly -and $Fresh -and (Test-Path $RunDir)) { Get-ChildItem $RunDir | Remove-Item -Recurse -Force }
$modsPath = Join-Path $RunDir 'mods'
if ($PackagedAssetsOnly) {
    # No -Force or destructive Fresh branch: a directory appearing after the
    # absent-path preflight must refuse, not silently reuse or wipe its world.
    New-Item -ItemType Directory -Path $RunDir -ErrorAction Stop | Out-Null
    New-Item -ItemType Directory -Path $modsPath -ErrorAction Stop | Out-Null
} else {
    New-Item -ItemType Directory -Force $modsPath | Out-Null
}
$nameComparer = if ($pathCmp -eq [StringComparison]::OrdinalIgnoreCase) { [StringComparer]::OrdinalIgnoreCase } else { [StringComparer]::Ordinal }
$explicitArchives = [Collections.Generic.HashSet[string]]::new($nameComparer)
if ($ModsDirectory) {
    $archives = @(Get-ChildItem -LiteralPath $ModsDirectory -File -Filter '*.mmc')
    if (-not $archives) { throw "No .mmc archives in $ModsDirectory" }
    if ($PackagedAssetsOnly -and @($archives | Where-Object {
        $_.Extension -cne '.mmc' -or ($_.Attributes -band [IO.FileAttributes]::ReparsePoint)
    }).Count) { throw '-PackagedAssetsOnly refuses linked or noncanonical .mmc inputs' }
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
$useScenarioCache = $startsEmpty -and -not $Benchmark -and -not $NoCache -and -not $PackagedAssetsOnly -and $env:MMC_SCENARIO_CACHE -ne 'off'
$mainCache = $null
if (-not $PackagedAssetsOnly) {
    if (-not $env:MODDEDMC_ASSET_JARS -or $useScenarioCache) {
        $mainCache = Join-Path (Split-Path (git -C $root rev-parse --path-format=absolute --git-common-dir) -Parent) 'cache'
    }
    if (-not $env:MODDEDMC_ASSET_JARS) {
        $jars = @(Get-ChildItem $mainCache -Filter '*.jar' -File -ErrorAction SilentlyContinue | ForEach-Object FullName)
        if ($jars) { $env:MODDEDMC_ASSET_JARS = $jars -join [IO.Path]::PathSeparator }
    }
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
if ($useScenarioCache) {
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
$script:p = $null
$script:normalStopConfirmed = $false
$script:started = $false
$script:packagedAssetBoots = 0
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

# Return the raw index of the first consecutive terminal reject-log directive.
# Trailing or interspersed comments/blank lines do not end the terminal group.
function Get-TerminalRejectStart([string[]]$Lines) {
    $start = $Lines.Count
    for ($i = $Lines.Count - 1; $i -ge 0; $i--) {
        $line = $Lines[$i].Trim()
        if (-not $line -or $line.StartsWith('#')) { continue }
        if (($line -split '\s+', 2)[0] -ne 'reject-log') { break }
        $start = $i
    }
    $start
}

function Test-TerminalRejectDeferral([string]$Verb, [int]$Index, [int]$Start, [bool]$NormalStop, [bool]$Exited) {
    $Verb -eq 'reject-log' -and $Index -ge $Start -and $NormalStop -and $Exited
}

function Get-ScenarioRejectMatches([string[]]$Lines, [string]$Pattern) {
    # Retain the ordinary runner's case-insensitive operator and regex inline overrides.
    $Lines -match $Pattern
}

function Get-NewLines {
    $line = $null
    while ($script:log.TryDequeue([ref]$line)) { $script:all.Add(($line -replace '\x1b\[[0-9;]*m', '')) }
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

if (-not ('ScenarioBootObserver' -as [type])) {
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
    $script:normalStopConfirmed = $false
    if ($PackagedAssetsOnly) {
        if ($script:p -and -not $script:p.HasExited) { throw '-PackagedAssetsOnly refuses overlapping server boots' }
        if ($CrashBoundary -or $DuringRecovery -or $script:packagedAssetBoots -ge 1024) {
            throw '-PackagedAssetsOnly requires at most 1024 normal boots'
        }
        $folder = Get-Item -LiteralPath $modsPath -Force
        if (-not $folder.PSIsContainer -or ($folder.Attributes -band [IO.FileAttributes]::ReparsePoint)) {
            throw '-PackagedAssetsOnly refuses a redirected mods directory'
        }
        # The pinned host creates mods/.cache for native extraction and package
        # keys. Admit that real directory only on later boots; inspect every
        # other direct entry, including raw native libraries and hidden files.
        $archives = @(Get-ChildItem -LiteralPath $modsPath -Force | Where-Object {
            -not ($script:packagedAssetBoots -gt 0 -and $_.Name -ceq '.cache' -and $_.PSIsContainer -and
                -not ($_.Attributes -band [IO.FileAttributes]::ReparsePoint))
        } | Sort-Object Name)
        if ($archives.Count -ne $RequiredMmcCount -or @($archives | Where-Object {
            $_.PSIsContainer -or $_.Extension -cne '.mmc' -or ($_.Attributes -band [IO.FileAttributes]::ReparsePoint)
        }).Count) { throw '-PackagedAssetsOnly requires exactly the declared regular .mmc archives' }
    } else {
        $archives = @(Get-StagedModFiles)
    }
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
    if ($PackagedAssetsOnly) {
        $psi.EnvironmentVariables['MODDEDMC_PACKAGED_ASSETS_ONLY'] = '1'
        $psi.EnvironmentVariables.Remove('MODDEDMC_ASSET_JARS')
        # Preserve INFO admission and WARN refusal logging even if the parent filters it.
        $psi.EnvironmentVariables['RUST_LOG'] = 'info'
    }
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
    $bootObserver = [ScenarioBootObserver]::new($script:p, $script:log)
    # Lines left from a previous server must not count as this one being ready.
    Get-NewLines | Out-Null
    # Expectations after a start search from its first line: mods may register before "Started server".
    $first = $script:all.Count
    $script:cursor = $first
    if ($PackagedAssetsOnly) {
        $script:packagedAssetBoots++
        $script:log.Enqueue("[scenario] packaged-assets-only=1 boot=$($script:packagedAssetBoots)")
    }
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
$terminalRejectStart = Get-TerminalRejectStart @($script:scenarioLines)
$terminalRejects = [Collections.Generic.List[string]]::new()
$lineIndex = -1

# Cleanup and the log also run when a step throws, so a failed run leaves no processes behind.
try {
    foreach ($raw in $script:scenarioLines) {
        $lineIndex++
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
                        if ($PackagedAssetsOnly -and ($source.PSIsContainer -or $source.Extension -cne '.mmc' -or
                            ($source.Attributes -band [IO.FileAttributes]::ReparsePoint))) {
                            throw '-PackagedAssetsOnly refuses non-regular or non-.mmc mod inputs'
                        }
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
                Add-ScenarioConfigDestination $script:configDestinations $destinationPath $destination
                if ((Get-Item -LiteralPath $sourcePath).Length -gt 64MB) { throw "config-file fixture exceeds 64 MiB: $source" }
                Assert-InitialConfigDestination $script:configRoot $destinationPath $destination
                New-Item -ItemType Directory -Force (Split-Path $destinationPath -Parent) | Out-Null
                Set-ScenarioConfig $sourcePath $destinationPath -Initial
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
                Set-ScenarioConfig $sourcePath $destinationPath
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
                if ($bots.ContainsKey($arg)) {
                    $prior = $bots[$arg]
                    Wait-PreviousBot $prior ($quitBots.Contains($prior)) $arg
                    $null = $quitBots.Remove($prior)
                }
                $psi = [Diagnostics.ProcessStartInfo]::new((Resolve-RepoPath $BotExe), "127.0.0.1:${Port} $arg")
                $psi.UseShellExecute = $false
                $psi.RedirectStandardInput = $true
                $psi.RedirectStandardOutput = $true
                $psi.RedirectStandardError = $true
                if ($Benchmark -or $ViewDistance -ne 4) { $psi.EnvironmentVariables['MODDEDMC_BOT_VIEW_DISTANCE'] = "$ViewDistance" }
                $script:bot = [Diagnostics.Process]::new()
                $script:bot.StartInfo = $psi
                # Drain each bot's output on the reader threads, even while PowerShell is
                # handling another bot. A backed-up pipe can delay a flight acknowledgement,
                # and Register-ObjectEvent actions can deliver lines out of order.
                $null = [ScenarioBootObserver]::new($script:bot, $script:log)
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
                $exitedAfterStop = $script:normalStopConfirmed -and $script:p -and $script:p.HasExited
                if (Test-TerminalRejectDeferral $verb $lineIndex $terminalRejectStart $script:normalStopConfirmed $exitedAfterStop) {
                    # A final bot may still be flushing output after a normal server stop.
                    # An active-server guard must keep immediate FailFast handling.
                    $terminalRejects.Add($arg)
                } else {
                    $lines = @(Get-NewLines)
                    if ($verb -eq 'reject-log') { $lines = $script:all }
                    $hits = @($lines -match $arg)
                    if ($hits.Count) { Write-Host "  FAIL: $($hits[0])" -ForegroundColor Red; $failures++ }
                    else { Write-Host "  ok: none" -ForegroundColor Green }
                }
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
                $script:normalStopConfirmed = $false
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
                    $script:normalStopConfirmed = $exitCode -eq 0
                    if ($exitCode -ne 0) { Write-Host "  FAIL: server exited with $exitCode" -ForegroundColor Red; $failures++ }
                }
                Start-Sleep -Milliseconds 300
                Get-NewLines | Out-Null
            }
            default { throw "unknown scenario verb: $verb" }
        }
        if ($FailFast -and $failures) {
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
# The normal stops and final bot cleanup have drained the retained stream.
# Earlier point-in-time rejections keep their original behavior.
foreach ($pattern in $terminalRejects) {
    $hits = @(Get-ScenarioRejectMatches $script:all.ToArray() $pattern)
    if ($hits.Count) { Write-Host "  FAIL: $($hits[0])" -ForegroundColor Red; $failures++ }
    else { Write-Host "  ok: none" -ForegroundColor Green }
    if ($FailFast -and $failures) { break }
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
if ($PackagedAssetsOnly -and -not $failures) {
    try {
        $receipt = Get-PackagedAssetReceipt (Join-Path $RunDir 'scenario.log') $declaredBoots
        Write-Host "[scenario] packaged-assets-only: $($receipt.Boots) complete normal boots, 0 local asset JAR admission/failure lines, log SHA256=$($receipt.LogSha256)"
    } catch {
        Write-Host "  FAIL: packaged asset receipt: $($_.Exception.Message)" -ForegroundColor Red
        $failures++
    }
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
