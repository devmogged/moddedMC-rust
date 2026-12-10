# Check actual prepared frame transforms, not an independently sampled animation clock.
param([Parameter(Mandatory)][string]$Report)
$ErrorActionPreference = 'Stop'
$r = Get-Content -LiteralPath $Report -Raw | ConvertFrom-Json
if ($r.status -ne 'PASS') { throw 'Harness scenario failed' }
$samples = @($r.steps | Where-Object { $_.step -match 'entity_presentation' } | ForEach-Object { $_.result })
if ($samples.Count -ne 6) { throw 'Expected three zombie, two stand and one turning-player frame' }
function Assert-Near([double]$Actual, [double]$Expected, [string]$Label) {
    if ([Math]::Abs($Actual - $Expected) -gt 0.00001) { throw "$Label expected $Expected, received $Actual" }
}
$livingX = @()
$livingZ = @()
$turned = $false
foreach ($sample in $samples) {
    $stand = $sample.entity -eq '00000000-0000-0000-0000-0000000051c3'
    $parts = $sample.worn_armor_parts
    if (!$parts -or !$parts.'head/mask' -or !$parts.'head/mask/breather1' -or !$parts.'head/mask/breather2') {
        throw 'Missing actual prepared mask and filter geometry'
    }
    $angle = ($sample.worn_armor_head_yaw - $sample.worn_armor_body_yaw) * 180 / [Math]::PI
    $wrapped = (($angle + 180) % 360 + 360) % 360 - 180
    $yaw = -0.3 * $wrapped * [Math]::PI / 180
    Assert-Near $parts.'head/mask'.yaw $yaw 'Mask relative yaw'
    if ([Math]::Abs($yaw) -gt 0.1) { $turned = $true }
    $age = $sample.worn_armor_age
    $xy = if ($stand) { 1 } else { 1 + 0.1 * ([Math]::Sin($age * 0.05) + 1) }
    $z = if ($stand) { 1 } else { 0.75 + 0.25 * ([Math]::Cos($age * 0.05) + 1) }
    foreach ($name in @('head/mask/breather1','head/mask/breather2')) {
        $filter = $parts.$name
        Assert-Near $filter.x_scale $xy "$name X"
        Assert-Near $filter.y_scale $xy "$name Y"
        Assert-Near $filter.z_scale $z "$name Z"
    }
    if (!$stand) { $livingX += $xy; $livingZ += $z }
    Write-Host ("{0} age={1:F3} mask yaw={2:F5} XY={3:F5} Z={4:F5}" -f $sample.entity,$age,$yaw,$xy,$z)
}
if (!$turned) { throw 'Never exercised a nonzero head/body relative yaw' }
if (($livingX | Measure-Object -Maximum).Maximum - ($livingX | Measure-Object -Minimum).Minimum -lt 0.03 -or
    ($livingZ | Measure-Object -Maximum).Maximum - ($livingZ | Measure-Object -Minimum).Minimum -lt 0.03) {
    throw 'Living filters did not sample meaningfully different breathing phases'
}
Write-Host 'All six prepared worn-model frames matched release motion; stand scale static.'
