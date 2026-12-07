# Pack the original Musket Mod 1.5.4 presentation without committing any assets.
param(
    [string] $ReleaseJar,
    [string] $OutDir,
    [switch] $Release
)
$ErrorActionPreference = 'Stop'
$root = Split-Path $PSScriptRoot -Parent
if (!$ReleaseJar) {
    $gitDir = git -C $root rev-parse --path-format=absolute --git-common-dir
    if ($LASTEXITCODE) { throw "Could not resolve the repository's shared cache" }
    $cache = Join-Path (Split-Path $gitDir -Parent) 'cache'
    $ReleaseJar = Join-Path $cache 'musketmod-1.21.1-neoforge-1.5.4.jar'
    if (!(Test-Path -LiteralPath $ReleaseJar)) {
        # The exact release checkout is an equivalent source for these assets.
        $ReleaseJar = Join-Path $cache 'musketmod-1.5.4-src'
    }
}
$assetPack = Join-Path $root "target\musketmod-release-$([Guid]::NewGuid()).zip"
try {
    python -B (Join-Path $root 'mods/musketmod/stage-release-assets.py') $ReleaseJar $assetPack
    if ($LASTEXITCODE) { throw "Musket Mod release asset staging failed ($LASTEXITCODE)" }
    $packArgs = @{
        Crate = 'musketmod'
        AssetPack = $assetPack
        ReplaceSoundDefinitions = @('assets/musketmod/sounds.json')
        ReplaceItemDefinitions = @('musket', 'musket_with_bayonet', 'musket_with_scope', 'blunderbuss', 'pistol' | ForEach-Object { "assets/musketmod/moddedmc/item_definitions/$_.json" })
        Release = $Release
    }
    if ($OutDir) { $packArgs.OutDir = $OutDir }
    & (Join-Path $PSScriptRoot 'pack-mod.ps1') @packArgs
} finally {
    if (Test-Path -LiteralPath $assetPack) { Remove-Item -LiteralPath $assetPack }
}
