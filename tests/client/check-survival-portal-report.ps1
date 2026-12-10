# Validate both full-pack client scenarios and randomized portal loot conservation.
param(
    [Parameter(Mandatory)][string]$Report,
    [Parameter(Mandatory)][string]$ModelReport
)
$ErrorActionPreference = 'Stop'
# The natural survival checkpoint uses the 31 public ports plus the two
# locally staged Cataclysm and Waystones archives. A reduced diagnostic pack
# must never be mistaken for acceptance, even if every client step passes.
$expected = @(
    'alexs-mobs', 'alexscaves', 'cataclysm', 'compasses', 'corpse',
    'create', 'create-central-kitchen', 'create-copper-zinc',
    'create-enchantment-industry', 'create-more-recipes', 'create-new-age',
    'create-recycle', 'create-ultimate-factory', 'createaddition',
    'easy-villagers', 'epic-knights', 'farmersdelight', 'legendary-monsters',
    'lootr', 'musketmod', 'polymorph', 'port-chunky', 'quark', 'railways',
    'recruits', 'refinedstorage', 'saints-dragons', 'siege-weapons',
    'small-ships', 'sophisticated-backpacks', 'sophisticated-storage',
    'storagenetwork', 'waystones'
) | Sort-Object
function Read-StrictReport($path, $scenario, $steps) {
    $run = Get-Content -LiteralPath $path -Raw | ConvertFrom-Json
    if ((Split-Path $run.scenario -Leaf) -cne $scenario) { throw "Expected $scenario." }
    if ($run.status -cne 'PASS' -or $run.steps.Count -ne $steps -or
        @($run.steps | Where-Object status -cne 'PASS').Count -or $run.steps[-1].step -cne 'stop') {
        throw "$scenario must pass all $steps steps, including strict rendering diagnostics."
    }
    $strict = @($run.steps | Where-Object step -ceq 'client assert_no_render_errors')
    if ($strict.Count -ne 1 -or $null -eq $strict[0].result.errors -or @($strict[0].result.errors).Count -or
        $strict[0].result.since_tick -ne 0 -or
        $strict[0].result.scope -cne 'renderer/reload ERROR and missing/failed asset WARN') {
        throw "Missing, narrowed or nonempty strict render diagnostics in $scenario."
    }
    $run
}
function Get-PackHashes($run, $report, $bootNames) {
    $reportDir = Split-Path -Parent (Resolve-Path -LiteralPath $report).Path
    $logDir = Join-Path $reportDir 'server'
    # Preserved evidence directories may place original logs beside report.json.
    if (-not (Test-Path -LiteralPath $logDir -PathType Container)) { $logDir = $reportDir }
    foreach ($name in $bootNames) {
        $path = Join-Path $logDir $name
        if ($run.artifacts -cnotcontains "server/$name" -or -not (Test-Path -LiteralPath $path -PathType Leaf)) {
            throw "Missing boot evidence: $path"
        }
        $loaded = @(Select-String -LiteralPath $path -Pattern 'INFO moddedmc: loaded ([^ ]+) [^ ]+ from mods[\\/]([^ ]+)\.mmc$' |
            ForEach-Object {
                $id = $_.Matches[0].Groups[1].Value
                if ($id -cne $_.Matches[0].Groups[2].Value) { throw "Package filename/ID mismatch in ${name}: $id" }
                $id
            } | Sort-Object)
        $summary = @(Select-String -LiteralPath $path -Pattern 'INFO moddedmc: loaded (\d+) mods in ')
        if ($summary.Count -ne 1 -or [int]$summary[0].Matches[0].Groups[1].Value -ne $expected.Count -or
            ($loaded -join ',') -cne ($expected -join ',')) {
            throw "Expected the exact 33-package BUJA roster in $path; observed $($loaded.Count) package loads."
        }
        $pack = @(Select-String -LiteralPath $path -Pattern 'INFO moddedmc: serving resource pack on port \d+ \(SHA-1 ([0-9a-f]{40})\)$')
        if ($pack.Count -ne 1) { throw "Missing or ambiguous generated resource pack SHA-1 in $path." }
        $pack[0].Matches[0].Groups[1].Value
    }
}

$modelRun = Read-StrictReport $ModelReport 'survival-pack-model-references.txt' 43
$run = Read-StrictReport $Report 'survival-generated-ruined-portal.txt' 151
$modelHashes = @(Get-PackHashes $modelRun $ModelReport @('console.log'))
$portalHashes = @(Get-PackHashes $run $Report @('console-1.log', 'console-2.log', 'console.log'))
if (@($modelHashes + $portalHashes | Sort-Object -Unique).Count -ne 1) {
    throw 'The model and portal scenarios did not serve the same generated resource pack on every boot.'
}
foreach ($index in 0, 14) {
    $model = "alexsmobs:moddedmc/display/hummingbird_feeder/$index"
    $display = @($modelRun.steps | Where-Object { $_.step -like 'client assert_item_displays *' -and $_.result.model -ceq $model })
    if ($display.Count -ne 1 -or $display[0].result.count -ne 1) { throw "Missing feeder display assertion: $model." }
}
$menus = @($run.steps | Where-Object { $_.step -like 'client read_screen*' })
if ($menus.Count -ne 4) { throw 'Expected four chest observations.' }
foreach ($menu in $menus) {
    $slots = @($menu.result.slots)
    if ($menu.result.class -ne 'net.minecraft.client.gui.screens.inventory.ContainerScreen' -or
        $slots.Count -ne 63 -or ($slots.index -join ',') -cne ((0..62) -join ',') -or
        $menu.result.cursor.count -ne 0 -or @($slots | Where-Object { $null -eq $_.damage }).Count) {
        throw 'Expected a complete chest menu with damage data and empty cursor.'
    }
}
function SlotsJson($menu) {
    $menu.result.slots | ConvertTo-Json -Depth 8 -Compress
}
function ItemTotals($slots) {
    @($slots | Where-Object { $_.count -gt 0 } | Group-Object item,damage | Sort-Object Name |
        ForEach-Object { '{0}: {1}' -f $_.Name, ($_.Group | Measure-Object count -Sum).Sum }) -join '|'
}
if ((SlotsJson $menus[0]) -cne (SlotsJson $menus[1])) { throw 'Unclaimed loot changed across restart.' }
if ((SlotsJson $menus[2]) -cne (SlotsJson $menus[3])) { throw 'Transferred loot changed across restart.' }
$before = @($menus[1].result.slots | Where-Object { $_.index -lt 27 -and $_.count -gt 0 })
$starter = @($menus[1].result.slots | Where-Object { $_.index -ge 27 -and $_.count -gt 0 })
$after = @($menus[2].result.slots | Where-Object { $_.index -ge 27 -and $_.count -gt 0 })
if (-not $before.Count -or -not $after.Count -or
    @($menus[2].result.slots | Where-Object { $_.index -lt 27 -and $_.count -gt 0 }).Count -or
    (ItemTotals ($before + $starter)) -cne (ItemTotals $after)) {
    throw 'Loot transfer did not conserve every observed item, count and damage value.'
}
$inventory = @($run.steps | Where-Object step -eq 'cmd data get entity TestClient Inventory')
if ($inventory.Count -ne 3 -or
    $inventory[1].result.output[0] -notmatch 'following entity data: \[\{Slot:' -or
    $inventory[1].result.output[0] -cne $inventory[2].result.output[0]) {
    throw 'The authoritative player inventory did not persist exactly.'
}
if ($starter.Count -eq 0) {
    if ($inventory[0].result.output[0] -cnotmatch 'following entity data: \[\]$') {
        throw 'Unexpected authoritative starter inventory.'
    }
} elseif ($starter.Count -eq 1 -and $starter[0].index -eq 54 -and
    $starter[0].item -ceq 'minecraft:book' -and $starter[0].count -eq 1 -and $starter[0].damage -eq 0) {
    # The client observes the vanilla book carrier, while the server records the
    # actual mod item. Require the exact gift before transfer and retain its ID,
    # components and hotbar slot afterward, allowing a merge of identical loot.
    $dictionary = '\{Slot: 0b, components: \{\}, count: ([1-9]\d*), id: "alexsmobs:animal_dictionary"\}'
    if ($inventory[0].result.output[0] -cnotmatch ('following entity data: \[' + $dictionary + '\]$') -or
        [int]$Matches[1] -ne 1) {
        throw 'The starter book carrier is not exactly one Animal Dictionary.'
    }
    if ($inventory[1].result.output[0] -cnotmatch $dictionary) {
        throw 'The authoritative Animal Dictionary was lost or changed during transfer.'
    }
    $dictionaryCount = [int]$Matches[1]
    $retained = @($after | Where-Object { $_.index -eq 54 -and $_.item -ceq 'minecraft:book' -and $_.damage -eq 0 })
    if ($retained.Count -ne 1 -or $retained[0].count -ne $dictionaryCount) {
        throw 'The retained dictionary does not match its client hotbar stack.'
    }
} else {
    throw 'Unexpected player inventory before portal loot transfer.'
}
Write-Output "Portal loot conserved: $($before.Count) chest stacks and $($starter.Count) starter stacks to $($after.Count) player stacks; both strict scenarios passed with the exact 33-package roster and resource pack $($modelHashes[0]) on all four boots."
