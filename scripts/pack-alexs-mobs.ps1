# Pack Alex's Mobs with the authorized local 1.22.9 release and source.
param(
    [string] $ReleaseJar,
    [string] $ReleaseSource,
    [string] $OutDir,
    [string] $LegacyClient,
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
    if ($LegacyClient) { $extra = @('--legacy-client', $LegacyClient) }
    python -B (Join-Path $PSScriptRoot 'stage-alexs-mobs-assets.py') --all-assets --jar $ReleaseJar --source $ReleaseSource --out $assetPack @extra
    if ($LASTEXITCODE) { throw "Alex's Mobs release asset staging failed ($LASTEXITCODE)" }

    Add-Type -AssemblyName System.IO.Compression.FileSystem
    $copies = @{}
    $archive = [IO.Compression.ZipFile]::OpenRead($assetPack)
    try {
        foreach ($entry in $archive.Entries) {
            if ($entry.FullName -cmatch '^assets/alexsmobs/book/animal_dictionary/en_us/([a-z0-9_]+)\.txt$') {
                $copies[$entry.FullName] = "data/alexsmobs/dictionary/$($Matches[1])"
            }
        }
    } finally { $archive.Dispose() }
    if (!$copies.Count) { throw 'No release dictionary entries found' }

    $packArgs = @{
        Crate = 'alexs-mobs'
        AssetPack = $assetPack
        ServerAssetCopies = $copies
        Release = $Release
    }
    if ($OutDir) { $packArgs.OutDir = $OutDir }
    & (Join-Path $PSScriptRoot 'pack-mod.ps1') @packArgs
} finally {
    if (Test-Path -LiteralPath $assetPack) {
        Remove-Item -LiteralPath $assetPack
    }
}
