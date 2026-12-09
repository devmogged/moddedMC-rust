# Validate randomized loot conservation in a completed strict real-client run.
param([Parameter(Mandatory)][string]$Report)
$ErrorActionPreference = 'Stop'
$run = Get-Content -LiteralPath $Report -Raw | ConvertFrom-Json
if ((Split-Path $run.scenario -Leaf) -ne 'survival-generated-ruined-portal.txt') {
    throw 'Expected the generated ruined-portal scenario.'
}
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
$reportDir = Split-Path -Parent (Resolve-Path -LiteralPath $Report).Path
$logDir = Join-Path $reportDir 'server'
# Preserved evidence directories place the three original logs beside report.json.
if (-not (Test-Path -LiteralPath $logDir -PathType Container)) { $logDir = $reportDir }
foreach ($name in 'console-1.log', 'console-2.log', 'console.log') {
    $path = Join-Path $logDir $name
    if ($run.artifacts -cnotcontains "server/$name" -or -not (Test-Path -LiteralPath $path -PathType Leaf)) {
        throw "Missing boot evidence: $name"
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
        throw "Expected the exact 33-package BUJA roster in $name; observed $($loaded.Count) package loads."
    }
}
if ($run.status -ne 'PASS' -or @($run.steps | Where-Object status -ne 'PASS').Count) {
    throw 'The full client scenario must pass, including strict rendering diagnostics.'
}
$strict = @($run.steps | Where-Object step -eq 'client assert_no_render_errors')
if ($strict.Count -ne 1 -or $null -eq $strict[0].result.errors -or @($strict[0].result.errors).Count) {
    throw 'Missing or nonempty strict render diagnostics.'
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
$after = @($menus[2].result.slots | Where-Object { $_.index -ge 27 -and $_.count -gt 0 })
if (-not $before.Count -or -not $after.Count -or
    @($menus[1].result.slots | Where-Object { $_.index -ge 27 -and $_.count -gt 0 }).Count -or
    @($menus[2].result.slots | Where-Object { $_.index -lt 27 -and $_.count -gt 0 }).Count -or
    (ItemTotals $before) -cne (ItemTotals $after)) {
    throw 'Loot transfer did not conserve every observed item, count and damage value.'
}
$inventory = @($run.steps | Where-Object step -eq 'cmd data get entity TestClient Inventory')
if ($inventory.Count -ne 3 -or $inventory[0].result.output[0] -notmatch 'following entity data: \[\]$' -or
    $inventory[1].result.output[0] -notmatch 'following entity data: \[\{Slot:' -or
    $inventory[1].result.output[0] -cne $inventory[2].result.output[0]) {
    throw 'The authoritative player inventory did not persist exactly.'
}
Write-Output "Portal loot conserved: $($before.Count) chest stacks to $($after.Count) player stacks; exact 33-package roster on all three boots, both restarts and strict rendering passed."
