# Pack Small Ships with the authorized local Fabric 1.20.1 release and source.
param(
    [string] $ReleaseJar,
    [string] $ReleaseSource,
    [string] $OutDir,
    [switch] $Release
)

$ErrorActionPreference = 'Stop'

if (!$ReleaseJar -or !$ReleaseSource) {
    $gitDir = git -C $PSScriptRoot rev-parse --path-format=absolute --git-common-dir
    if ($LASTEXITCODE) { throw "Could not resolve the repository's shared cache" }
    $cache = Join-Path (Split-Path $gitDir -Parent) 'cache'
    if (!$ReleaseJar) { $ReleaseJar = Join-Path $cache 'smallships-2.0.2-fabric-1.20.1.jar' }
    if (!$ReleaseSource) { $ReleaseSource = Join-Path $cache 'smallships-2.0.2-src' }
}

$root = Split-Path $PSScriptRoot -Parent
$assetPack = Join-Path $root "target\small-ships-release-$([Guid]::NewGuid()).zip"
try {
    python -B (Join-Path $PSScriptRoot 'stage-small-ships-assets.py') $ReleaseJar $assetPack --authorized --item-art --rigs-source $ReleaseSource
    if ($LASTEXITCODE) { throw "Small Ships release asset staging failed ($LASTEXITCODE)" }

    $packArgs = @{
        Crate = 'small-ships'
        AssetPack = $assetPack
        Features = @('original-assets', 'original-rigs')
        ServerAssetCopies = @{
            'assets/smallships/sounds.json' = 'data/smallships/client_audio/sounds'
            'assets/smallships/moddedmc/small_ships_rigs.json' = 'data/smallships/client_rigs/manifest'
        }
        Release = $Release
    }
    if ($OutDir) { $packArgs.OutDir = $OutDir }
    & (Join-Path $PSScriptRoot 'pack-mod.ps1') @packArgs
} finally {
    if (Test-Path -LiteralPath $assetPack) {
        Remove-Item -LiteralPath $assetPack
    }
}
