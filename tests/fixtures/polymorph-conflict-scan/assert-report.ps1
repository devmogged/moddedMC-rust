param([Parameter(Mandatory)][string]$RunDir)
$ErrorActionPreference = 'Stop'
$report = Get-Content -LiteralPath (Join-Path $RunDir 'logs/polymorph-conflicts.log') -Raw
$sections = @{}
$section = ''
foreach ($line in ($report -split '\r?\n')) {
    if ($line -match '^minecraft:(\w+) recipe conflicts \(\d+\)$') {
        $section = $Matches[1]
        $sections[$section] = @()
    } elseif ($section) {
        $sections[$section] += $line
    }
}
function Assert-Group($kind, $first, $second) {
    $rows = @($sections[$kind] | Where-Object {
        $_ -match '^\d+\. ' -and
        ($_ -split ', |^\d+\. ') -contains $first -and
        ($_ -split ', |^\d+\. ') -contains $second
    })
    if ($rows.Count -ne 1) { throw "Missing or duplicate $kind group for $first and $second" }
}
Assert-Group crafting 'polymorph_test:01_diamond' 'polymorph_test:02_emerald'
Assert-Group crafting 'polymorph_scan:shape_horizontal_a' 'polymorph_scan:shape_horizontal_b'
Assert-Group smelting 'polymorph_test:smelting_1' 'polymorph_test:smelting_2'
Assert-Group blasting 'polymorph_test:blasting_1' 'polymorph_test:blasting_2'
Assert-Group smoking 'polymorph_test:smoking_1' 'polymorph_test:smoking_2'
Assert-Group smithing 'polymorph_test:smithing_1' 'polymorph_test:smithing_2'
if ($report -match 'polymorph_scan:shape_(vertical|unrelated)') {
    throw 'Nonconflicting shaped recipe incorrectly grouped'
}
if ($report -notmatch '(?m)^Skipped special recipes\r?\nminecraft:[a-z0-9_./-]+') {
    throw 'Special crafting recipes were not reported separately'
}
Write-Host 'Polymorph conflict report: all five types, shape and alternatives, special recipes passed'
