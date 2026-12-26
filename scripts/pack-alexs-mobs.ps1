# Pack Alex's Mobs with the authorized local 1.22.9 release and source.
param(
    [string] $ReleaseJar,
    [string] $ReleaseSource,
    [string] $OutDir,
    [string] $LegacyClient,
    [switch] $ReviewedItemContexts,
    [switch] $Release
)

$ErrorActionPreference = 'Stop'
if (!$ReleaseJar -or !$ReleaseSource) {
    $gitDir = git -C $PSScriptRoot rev-parse --path-format=absolute --git-common-dir
    if ($LASTEXITCODE) { throw 'Could not resolve the shared cache' }
    $cache = Join-Path (Split-Path $gitDir -Parent) 'cache'
    if (!$ReleaseJar) { $ReleaseJar = Join-Path $cache 'alexsmobs-1.22.9.jar' }
    if (!$ReleaseSource) { $ReleaseSource = Join-Path $cache 'alexs-mobs-1.22.9-src' }
}

$root = Split-Path $PSScriptRoot -Parent
$assetPack = Join-Path $root "target\alexs-mobs-release-$([Guid]::NewGuid()).zip"
try {
    $extra = @()
    if ($LegacyClient) { $extra += @('--legacy-client', $LegacyClient) }
    if ($ReviewedItemContexts) { $extra += '--reviewed-items' }
    python -B (Join-Path $PSScriptRoot 'stage-alexs-mobs-assets.py') --all-assets --jar $ReleaseJar --source $ReleaseSource --out $assetPack @extra
    if ($LASTEXITCODE) { throw "Alex's Mobs release asset staging failed ($LASTEXITCODE)" }

    $packArgs = @{
        Crate = 'alexs-mobs'
        AssetPack = $assetPack
        BookJar = $ReleaseJar
        Release = $Release
    }
    if ($OutDir) { $packArgs.OutDir = $OutDir }
    & (Join-Path $PSScriptRoot 'pack-mod.ps1') @packArgs
} finally {
    if (Test-Path -LiteralPath $assetPack) {
        Remove-Item -LiteralPath $assetPack
    }
}
