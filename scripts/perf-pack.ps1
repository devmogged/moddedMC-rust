# Pack the native mods from this revision, including its own SDK and dependency list.
param([Parameter(Mandatory)] [string]$Checkout, [Parameter(Mandatory)] [string]$OutDir)
$ErrorActionPreference = 'Stop'
$root = (Resolve-Path -LiteralPath $Checkout).Path
$out = (New-Item -ItemType Directory -Force -Path $OutDir).FullName
if (Get-ChildItem -LiteralPath $out -Filter '*.mmc') { throw "Expected an empty mod directory at $out" }
Push-Location $root
try {
    $metadata = cargo metadata --format-version 1 --no-deps | ConvertFrom-Json
    if ($LASTEXITCODE -or !$metadata) { throw 'Cannot resolve workspace mods' }
    $mods = @($metadata.packages | Where-Object {
        (Split-Path (Split-Path $_.manifest_path -Parent) -Parent) -eq (Join-Path $root 'mods') -and
        $_.name -ne 'counter' -and ($_.targets | Where-Object { $_.crate_types -contains 'cdylib' })
    })
    if (!$mods.Count) { throw 'No native mods found' }
    foreach ($mod in $mods) { & ./scripts/pack-mod.ps1 -Crate $mod.name -OutDir $out }
    if (@(Get-ChildItem -LiteralPath $out -Filter '*.mmc').Count -ne $mods.Count) { throw 'Incomplete mod pack' }
    Write-Host "Packed $($mods.Count) mods from $root"
} finally { Pop-Location }
