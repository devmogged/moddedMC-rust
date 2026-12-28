# Pack Alex's Mobs with the authorized local 1.22.9 release and source.
param(
    [string] $ReleaseJar,
    [string] $ReleaseSource,
    [string] $OutDir,
    [string] $LegacyClient,
    [switch] $ReviewedItemContexts,
    [switch] $Release,
    [string] $CitadelJar
)

$ErrorActionPreference = 'Stop'
if (!$ReleaseJar -or !$ReleaseSource -or !$CitadelJar) {
    $gitDir = git -C $PSScriptRoot rev-parse --path-format=absolute --git-common-dir
    if ($LASTEXITCODE) { throw 'Could not resolve the shared cache' }
    $cache = Join-Path (Split-Path $gitDir -Parent) 'cache'
    if (!$CitadelJar) { $CitadelJar = Join-Path $cache 'citadel-2.6.0-1.20.1.jar' }
    if (!$ReleaseJar) { $ReleaseJar = Join-Path $cache 'alexsmobs-1.22.9.jar' }
    if (!$ReleaseSource) { $ReleaseSource = Join-Path $cache 'alexs-mobs-1.22.9-src' }
}

$root = Split-Path $PSScriptRoot -Parent
if (!(Test-Path -LiteralPath $CitadelJar -PathType Leaf)) {
    throw 'Supply -CitadelJar with the Citadel 2.6.0 JAR for the illustrated Animal Dictionary.'
}
if (!$OutDir) { $OutDir = Join-Path $root 'target/mods' }
$nonce = [Guid]::NewGuid().ToString('N')
$work = Join-Path $root "cache/alexs-mobs-release-$nonce"
$null = New-Item -ItemType Directory -Path $work
$assetPack = Join-Path $work 'art.zip'
$plain = Join-Path $work 'alexs-mobs.mmc'
$complete = Join-Path $work 'illustrated.mmc'
$scratch = $null
try {
    $extra = @()
    if ($LegacyClient) { $extra += @('--legacy-client', $LegacyClient) }
    if ($ReviewedItemContexts) { $extra += '--reviewed-items' }
    python -B (Join-Path $PSScriptRoot 'stage-alexs-mobs-assets.py') --all-assets --jar $ReleaseJar --source $ReleaseSource --out $assetPack @extra
    if ($LASTEXITCODE) { throw "Alex's Mobs release asset staging failed ($LASTEXITCODE)" }

    python -B (Join-Path $PSScriptRoot 'alexs_mobs_armor.py') $assetPack $ReleaseJar $ReleaseSource
    if ($LASTEXITCODE) { throw "Armor staging failed ($LASTEXITCODE)" }

    $packArgs = @{
        Features = @('release-armor')
        Crate = 'alexs-mobs'
        AssetPack = $assetPack
        BookJar = $ReleaseJar
        Release = $Release
    }
    $packArgs.OutDir = $work
    & (Join-Path $PSScriptRoot 'pack-mod.ps1') @packArgs
    python -B (Join-Path $PSScriptRoot 'stage-alexs-dictionary.py') --input $plain --output $complete --jar $ReleaseJar --source $ReleaseSource --citadel $CitadelJar --expect-models 98
    if ($LASTEXITCODE) { throw "Animal Dictionary staging failed ($LASTEXITCODE)" }

    # Publish the complete archive atomically, including across volumes.
    $null = New-Item -ItemType Directory -Force -Path $OutDir
    $to = (Resolve-Path -LiteralPath $OutDir).Path
    $out = Join-Path $to 'alexs-mobs.mmc'
    $scratch = Join-Path $to ".alexs-mobs-$nonce.tmp"
    [IO.File]::Copy($complete, $scratch)
    if ([IO.File]::Exists($out)) {
        [IO.File]::Replace($scratch, $out, [NullString]::Value)
    } else {
        [IO.File]::Move($scratch, $out)
    }
    Write-Host "packed illustrated dictionary in $out ($((Get-Item -LiteralPath $out).Length) bytes)"
} finally {
    foreach ($file in @($scratch, $complete, $plain, $assetPack)) {
        if ($file -and [IO.File]::Exists($file)) { [IO.File]::Delete($file) }
    }
    [IO.Directory]::Delete($work)
}
