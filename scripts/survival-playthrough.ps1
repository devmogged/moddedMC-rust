# Run the survival progression fixtures against Java 26.3 and a pack build.
param(
    [Parameter(Mandatory)] [string]$Harness,
    [Parameter(Mandatory)] [string]$ServerJar,
    [Parameter(Mandatory)] [string]$Subject,
    [Parameter(Mandatory)] [string]$Bot,
    [string]$Mods,
    [ValidateSet('fresh-spawn', 'spawn-radius', 'natural-crafting', 'nether-advancement', 'spawn-protection', 'mining', 'first-night', 'supplies', 'zombie-combat', 'skeleton-ranged', 'creeper-explosion', 'passive-follow', 'spawn-light', 'generated-village', 'villager-job', 'villager-trade', 'villager-breeding', 'raid', 'raid-active-wave', 'raid-hard-bonus', 'raid-victory',
        'redstone', 'redstone-interacting', 'observer-piston', 'respawn',
        'pack-smoke', 'nether-entry', 'structures', 'bastion-treasure', 'nether-barter', 'fortress-spawner', 'nether-eyes', 'brewing',
        'smithing', 'grindstone', 'anvil', 'enchanting',
        'stronghold-eye', 'generated-stronghold', 'end-arena', 'end-restart', 'dragon-parts', 'dragon-victory', 'end-gateway', 'shulker-combat', 'end-city', 'journey')]
    [ValidateNotNullOrEmpty()] [string[]]$Stage = @('pack-smoke', 'fresh-spawn', 'spawn-radius', 'natural-crafting', 'spawn-protection', 'mining', 'first-night', 'supplies', 'zombie-combat', 'skeleton-ranged', 'creeper-explosion', 'passive-follow', 'spawn-light',
        'generated-village', 'villager-job', 'villager-trade', 'villager-breeding', 'raid', 'raid-active-wave', 'raid-hard-bonus', 'raid-victory',
        'redstone', 'redstone-interacting', 'observer-piston', 'respawn', 'smithing', 'grindstone', 'anvil', 'enchanting', 'nether-entry', 'nether-advancement',
        'structures', 'bastion-treasure', 'nether-barter', 'fortress-spawner', 'nether-eyes', 'brewing',
        'stronghold-eye', 'generated-stronghold', 'end-arena', 'end-restart', 'dragon-parts', 'dragon-victory', 'end-gateway', 'shulker-combat', 'end-city', 'journey'),
    [switch]$Client,
    [string]$ClientRunRoot = 'run/cl',
    [ValidateRange(1024, 65534)] [int]$ClientPort = 27460,
    [ValidateRange(1024, 65534)] [int]$RestartPort = 27462,
    [switch]$KeepWorlds
)
$ErrorActionPreference = 'Stop'

$harnessPath = (Resolve-Path -LiteralPath $Harness).Path
$serverJarPath = (Resolve-Path -LiteralPath $ServerJar).Path
$subjectPath = (Resolve-Path -LiteralPath $Subject).Path
$botPath = (Resolve-Path -LiteralPath $Bot).Path
$artifacts = @($harnessPath, $serverJarPath, $subjectPath, $botPath)
$modArgs = @()
$packages = @()
if ($Mods) {
    $modsPath = (Resolve-Path -LiteralPath $Mods).Path
    $packages = @(Get-ChildItem -LiteralPath $modsPath -Filter '*.mmc' -File | Sort-Object Name)
    if ($packages.Count -eq 0) { throw "No .mmc packages in $modsPath" }
    $artifacts += $packages.FullName
    $modArgs = @('--subject-mods', $modsPath)
}

# The natural route follows the generated BUJA forest, including mod-added trees.
# Keep the unmodded baseline independent of that terrain.
if (!$packages.Count -and 'natural-crafting' -in $Stage) {
    if ($PSBoundParameters.ContainsKey('Stage')) {
        throw 'natural-crafting requires the BUJA mod directory (-Mods)'
    }
    $Stage = @($Stage | Where-Object { $_ -ne 'natural-crafting' })
}

$scenarios = @{
    'spawn-radius' = 'survival-spawn-radius.txt'
    'spawn-protection' = 'survival-spawn-protection.txt'
    'mining' = 'bot-mining.txt'
    'first-night' = 'survival-first-night.txt'
    'supplies' = 'survival-supplies.txt'
    'zombie-combat' = 'survival-zombie-combat.txt'
    'skeleton-ranged' = 'survival-skeleton-ranged.txt'
    'creeper-explosion' = 'survival-creeper-explosion.txt'
    'passive-follow' = 'survival-passive-follow.txt'
    'spawn-light' = 'survival-spawn-light.txt'
    'villager-job' = 'survival-villager-job.txt'
    'villager-breeding' = 'survival-villager-breeding.txt'
    'redstone' = 'repeater-chain.txt'
    'redstone-interacting' = 'redstone-interacting-circuits.txt'
    'observer-piston' = 'observer-piston.txt'
    'respawn' = 'survival-respawn.txt'
    'smithing' = 'survival-smithing.txt'
    'grindstone' = 'survival-grindstone.txt'
    'anvil' = 'survival-anvil.txt'
    'nether-entry' = 'survival-nether-entry.txt'
    'structures' = 'survival-structures.txt'
    'brewing' = 'survival-brewing.txt'
    'stronghold-eye' = 'survival-stronghold-eye.txt'
    'end-arena' = 'survival-end-arena.txt'
    'dragon-parts' = 'survival-dragon-parts.txt'
    'shulker-combat' = 'survival-shulker-combat.txt'
}
$clientScenarios = @{
    'spawn-radius' = 'survival-spawn-radius.txt'
    'natural-crafting' = 'survival-inventory-crafting.txt'
    'nether-advancement' = 'survival-nether-travel-advancement.txt'
    'raid-active-wave' = 'survival-raid-active-wave-restart.txt'
    'first-night' = 'survival-crafting.txt'
    'end-arena' = 'survival-end-entry.txt'
    'dragon-victory' = 'survival-dragon-victory.txt'
    'enchanting' = 'survival-enchanting.txt'
}
# The native combat client fixture deliberately requires the full resource pack.
if ($packages.Count) { $clientScenarios['skeleton-ranged'] = 'survival-native-combat.txt' }
$restartScenarios = @{
    'natural-crafting' = 'survival-natural-crafting.txt'
    'nether-advancement' = 'survival-nether-travel-advancement.txt'
    'pack-smoke' = 'survival-pack-smoke.txt'
    'fresh-spawn' = 'survival-fresh-spawn.txt'
    'generated-village' = 'survival-generated-village.txt'
    'villager-trade' = 'survival-villager-trade.txt'
    'raid' = 'survival-raid.txt'
    'raid-active-wave' = 'survival-raid-active-wave-restart.txt'
    'raid-victory' = 'survival-raid-victory.txt'
    'raid-hard-bonus' = 'survival-raid-hard-bonus.txt'
    'bastion-treasure' = 'survival-bastion-treasure.txt'
    'nether-barter' = 'survival-nether-barter.txt'
    'fortress-spawner' = 'survival-fortress-spawner.txt'
    'nether-eyes' = 'survival-nether-eyes.txt'
    'generated-stronghold' = 'survival-generated-stronghold.txt'
    'end-restart' = 'survival-end-restart.txt'
    'dragon-victory' = 'survival-dragon-victory.txt'
    'end-gateway' = 'survival-end-gateway.txt'
    'end-city' = 'survival-end-city.txt'
    'journey' = 'survival-journey.txt'
}
if ($packages.Name -contains 'corpse.mmc') { $restartScenarios['respawn'] = 'corpse-history.txt' }

# A default headless run omits client-only stages. Never silently drop an
# explicit request, even when some other selected stage could still pass.
foreach ($name in $Stage) {
    if ($scenarios.ContainsKey($name) -or $restartScenarios.ContainsKey($name)) { continue }
    if (!$clientScenarios.ContainsKey($name)) { throw "No survival fixture for $name" }
    if (!$Client -and $PSBoundParameters.ContainsKey('Stage')) { throw "$name requires -Client" }
}

$root = Split-Path $PSScriptRoot -Parent
$runId = (Get-Date -Format 'yyyyMMdd-HHmmss') + '-' + [Guid]::NewGuid().ToString('N').Substring(0, 8)
$runRelative = "run/survival-playthrough/$runId"
$runRoot = Join-Path $root $runRelative
New-Item -ItemType Directory -Path $runRoot -Force | Out-Null
Get-FileHash -Algorithm SHA256 -LiteralPath $artifacts |
    Select-Object Hash, Path |
    ConvertTo-Json |
    Set-Content -LiteralPath (Join-Path $runRoot 'artifacts.json') -Encoding UTF8

$keepArgs = @()
if ($KeepWorlds) { $keepArgs += '--keep' }
$failed = $false
Push-Location $root
try {
    $modDirective = @()
    if ($packages.Count -and @($Stage | Where-Object { $restartScenarios.ContainsKey($_) }).Count) {
        $stagedMods = Join-Path $runRoot 'mods'
        New-Item -ItemType Directory -Path $stagedMods | Out-Null
        Copy-Item -LiteralPath $packages.FullName -Destination $stagedMods
        $modDirective = @("mods $runRelative/mods/*.mmc")
    }
    foreach ($name in $Stage) {
        if ($restartScenarios.ContainsKey($name)) {
            $scenario = Join-Path 'tests/scenarios' $restartScenarios[$name]
            $stagedScenario = Join-Path $runRoot "$name.txt"
            $steps = foreach ($line in Get-Content -LiteralPath $scenario) {
                if ($line -match '^mods\s') { continue }
                $line
            }
            ($modDirective + @($steps)) |
                Set-Content -LiteralPath $stagedScenario -Encoding UTF8
            $argsForRestart = @('-NoProfile', '-File', 'scripts/scenario.ps1', '-Scenario', $stagedScenario,
                '-RunDir', "$runRelative/$name", '-Port', $RestartPort, '-Seed', 12345,
                '-Exe', $subjectPath, '-BotExe', $botPath)
            if ($packages.Count) { $argsForRestart += @('-Compression', '-RequiredMmcCount', $packages.Count) }
            if ($name -eq 'raid-victory') {
                $raidData = Join-Path $runRoot "$name/world/dimensions/minecraft/overworld/data/minecraft"
                New-Item -ItemType Directory -Path $raidData -Force | Out-Null
                Copy-Item -LiteralPath 'tests/fixtures/survival/final-raid-wave.dat' -Destination (Join-Path $raidData 'raids.dat')
            }
            if ($KeepWorlds) { $argsForRestart += '-Keep' }
            & powershell.exe @argsForRestart | Set-Content -LiteralPath (Join-Path $runRoot "$name.log") -Encoding UTF8
            $code = $LASTEXITCODE
            Write-Host "$name exit code $code"
            $failed = $failed -or ($code -ne 0)
            continue
        }
        if (!$scenarios.ContainsKey($name)) { continue }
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
            $scenario = Join-Path 'tests/client' $clientScenarios[$name]
            $argsForClient = @('client', $scenario, '--subject', $subjectPath,
                '--port', $ClientPort, '--run-root', $ClientRunRoot, '--json')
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
