# Verify a retained, disposable high-state fixture registry, never modify it.
param(
    [Parameter(Mandatory)] [string]$Registry,
    [switch]$IncludeKinetics
)
$ErrorActionPreference = 'Stop'
$entry = Get-Item -LiteralPath $Registry
if ($entry.PSIsContainer -or $entry.Name -ne 'registry.dat' -or
    ($entry.Attributes -band [IO.FileAttributes]::ReparsePoint)) {
    throw 'Expected a regular retained registry.dat'
}
$data = Get-Content -Raw -LiteralPath $entry.FullName | ConvertFrom-Json
$reservation = 425981
if ($data.states.'test:removed{}' -ne $reservation) {
    throw 'Historical state reservation absent or changed'
}
$states = @($data.states.PSObject.Properties | Where-Object Name -ne 'test:removed{}')
$create = @($states | Where-Object { $_.Name.StartsWith('create:', [StringComparison]::Ordinal) })
if ($create.Count -eq 0) { throw 'No registered Create states' }
$wall = @($create | Where-Object { $_.Name.StartsWith('create:cut_andesite_wall{', [StringComparison]::Ordinal) })
if ($wall.Count -ne 324) { throw "Expected 324 wall states; got $($wall.Count)" }
$ids = [Collections.Generic.HashSet[uint32]]::new()
foreach ($state in $states) {
    if ([uint32]$state.Value -le $reservation -or !$ids.Add([uint32]$state.Value)) {
        throw "Invalid or duplicate runtime state ID: $($state.Name) = $($state.Value)"
    }
}
$kinetic = @($states | Where-Object { $_.Name.StartsWith('kinetic_fixture:', [StringComparison]::Ordinal) })
if ($IncludeKinetics) {
    $expected = @(
        'kinetic_fixture:generator{"axis":"x"}'
        'kinetic_fixture:generator{"axis":"y"}'
        'kinetic_fixture:generator{"axis":"z"}'
        'kinetic_fixture:consumer{"powered":"false"}'
        'kinetic_fixture:consumer{"powered":"true"}'
    )
    if ($kinetic.Count -ne $expected.Count) {
        throw "Expected five kinetic fixture states; got $($kinetic.Count)"
    }
    foreach ($name in $expected) {
        if ($name -cnotin $kinetic.Name) {
            throw "Missing kinetic fixture state: $name"
        }
    }
}
$values = @($create | ForEach-Object { [uint32]$_.Value })
$range = $values | Measure-Object -Minimum -Maximum
[pscustomobject]@{
    registry_sha256 = (Get-FileHash -LiteralPath $entry.FullName -Algorithm SHA256).Hash
    reservation = $reservation
    create_states = $create.Count
    wall_states = $wall.Count
    all_states = $states.Count
    kinetic_states = $kinetic.Count
    kinetic_ids = @($kinetic | Sort-Object Name | ForEach-Object {
        [pscustomobject]@{ name = $_.Name; id = [uint32]$_.Value }
    })
    min = $range.Minimum
    max = $range.Maximum
} | ConvertTo-Json -Depth 4 -Compress
