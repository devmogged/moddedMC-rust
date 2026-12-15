# Local builds only. The publisher reserves the original art, sounds and structure templates.
param(
    [Parameter(Mandatory)] [string] $ReleaseJar,
    [Parameter(Mandatory)] [string] $ClientJar,
    [string] $OutDir,
    [switch] $Release
)
$ErrorActionPreference = 'Stop'
$root = Split-Path $PSScriptRoot -Parent
$assetPack = Join-Path $root "target/legendary-release-$([Guid]::NewGuid()).zip"
try {
    python -B (Join-Path $PSScriptRoot 'stage-legendary-monsters-assets.py') $ReleaseJar $ClientJar $assetPack
    if ($LASTEXITCODE) { throw "Legendary Monsters asset staging failed ($LASTEXITCODE)" }
    $packArgs = @{
        Crate = 'legendary-monsters'
        AssetPack = $assetPack
        IncludeStructureTemplates = $true
        Release = $Release
    }
    if ($OutDir) { $packArgs.OutDir = $OutDir }
    & (Join-Path $PSScriptRoot 'pack-mod.ps1') @packArgs
} finally {
    if (Test-Path -LiteralPath $assetPack) {
        Remove-Item -LiteralPath $assetPack
    }
}
