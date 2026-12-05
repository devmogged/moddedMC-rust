# Run the survival progression fixtures against Java 26.3 and a pack build.
param(
    [Parameter(Mandatory)] [string]$Harness,
    [Parameter(Mandatory)] [string]$ServerJar,
    [Parameter(Mandatory)] [string]$Subject,
    [Parameter(Mandatory)] [string]$Bot,
    [string]$Mods,
    [ValidateSet('mining', 'first-night', 'supplies', 'zombie-combat', 'villager-job', 'redstone', 'respawn',
        'nether-entry', 'structures', 'brewing', 'stronghold-eye', 'end-arena')]
    [string[]]$Stage = @('mining', 'first-night', 'supplies', 'zombie-combat', 'villager-job',
        'redstone', 'respawn', 'nether-entry', 'structures', 'brewing', 'stronghold-eye', 'end-arena'),
    [switch]$Client,
    [ValidateRange(1024, 65534)] [int]$ClientPort = 27460,
    [switch]$KeepWorlds
)
$ErrorActionPreference = 'Stop'

$harnessPath = (Resolve-Path -LiteralPath $Harness).Path
$serverJarPath = (Resolve-Path -LiteralPath $ServerJar).Path
$subjectPath = (Resolve-Path -LiteralPath $Subject).Path
$botPath = (Resolve-Path -LiteralPath $Bot).Path
$artifacts = @($harnessPath, $serverJarPath, $subjectPath, $botPath)
$modArgs = @()
if ($Mods) {
    $modsPath = (Resolve-Path -LiteralPath $Mods).Path
    $packages = @(Get-ChildItem -LiteralPath $modsPath -Filter '*.mmc' -File | Sort-Object Name)
    if ($packages.Count -eq 0) { throw "No .mmc packages in $modsPath" }
    $artifacts += $packages.FullName
    $modArgs = @('--subject-mods', $modsPath)
}

$root = Split-Path $PSScriptRoot -Parent
$runId = (Get-Date -Format 'yyyyMMdd-HHmmss') + '-' + [Guid]::NewGuid().ToString('N').Substring(0, 8)
$runRoot = Join-Path $root "run/survival-playthrough/$runId"
New-Item -ItemType Directory -Path $runRoot -Force | Out-Null
Get-FileHash -Algorithm SHA256 -LiteralPath $artifacts |
    Select-Object Hash, Path |
    ConvertTo-Json |
    Set-Content -LiteralPath (Join-Path $runRoot 'artifacts.json') -Encoding UTF8

$scenarios = @{
    'mining' = 'bot-mining.txt'
    'first-night' = 'survival-first-night.txt'
    'supplies' = 'survival-supplies.txt'
    'zombie-combat' = 'survival-zombie-combat.txt'
    'villager-job' = 'survival-villager-job.txt'
    'redstone' = 'repeater-chain.txt'
    'respawn' = 'survival-respawn.txt'
    'nether-entry' = 'survival-nether-entry.txt'
    'structures' = 'survival-structures.txt'
    'brewing' = 'survival-brewing.txt'
    'stronghold-eye' = 'survival-stronghold-eye.txt'
    'end-arena' = 'survival-end-arena.txt'
}
$clientScenarios = @{
    'first-night' = 'survival-crafting.txt'
    'end-arena' = 'survival-end-entry.txt'
}
$keepArgs = @()
if ($KeepWorlds) { $keepArgs += '--keep' }
$failed = $false
Push-Location $root
try {
    foreach ($name in $Stage) {
        $scenario = Join-Path 'tests/harness' $scenarios[$name]
        $run = Join-Path $runRoot $name
        $argsForRun = @('run', $scenario, '--reference', "vanilla:$serverJarPath",
            '--subject', $subjectPath, '--bot', $botPath, '--run-root', $run, '--json')
        $report = & $harnessPath @argsForRun @modArgs @keepArgs
        $code = $LASTEXITCODE
        $report | Set-Content -LiteralPath (Join-Path $runRoot "$name.json") -Encoding UTF8
        Write-Host "$name exit code $code"
        $failed = $failed -or ($code -ne 0)
    }
    if ($Client) {
        foreach ($name in $Stage | Where-Object { $clientScenarios.ContainsKey($_) }) {
            $run = Join-Path $runRoot "client-$name"
            $scenario = Join-Path 'tests/client' $clientScenarios[$name]
            $argsForClient = @('client', $scenario, '--subject', $subjectPath,
                '--port', $ClientPort, '--run-root', $run, '--json')
            $report = & $harnessPath @argsForClient @modArgs
            $code = $LASTEXITCODE
            $report | Set-Content -LiteralPath (Join-Path $runRoot "client-$name.json") -Encoding UTF8
            Write-Host "client $name exit code $code"
            $failed = $failed -or ($code -ne 0)
        }
    }
} finally {
    Pop-Location
}
Write-Host "Survival reports in $runRoot"
if ($failed) { exit 1 }
