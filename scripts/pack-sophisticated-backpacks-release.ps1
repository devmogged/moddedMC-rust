# Pack the exact local Sophisticated Backpacks release art and tool registry.
param(
    [string] $ReleaseJar,
    # Optional authorized 26.3-3.26.26.2276 JAR, for sleeping-bag preview art only.
    [string] $SleepingPreviewJar,
    [string] $OutDir,
    [switch] $Release
)
$ErrorActionPreference = 'Stop'
if (!$ReleaseJar) {
    $gitDir = git -C $PSScriptRoot rev-parse --path-format=absolute --git-common-dir
    if ($LASTEXITCODE) { throw "Could not resolve the repository's shared cache" }
    $ReleaseJar = Join-Path (Split-Path $gitDir -Parent) 'cache/sophisticatedbackpacks-26.3-3.26.23.2266.jar'
}
$root = Split-Path $PSScriptRoot -Parent
$assetPack = Join-Path $root "target\backpacks-release-$([Guid]::NewGuid()).zip"
try {
    $stageArgs = @($ReleaseJar, $assetPack)
    if ($SleepingPreviewJar) { $stageArgs += @('--sleeping-preview-jar', $SleepingPreviewJar) }
    python -B (Join-Path $PSScriptRoot 'stage-sophisticated-backpacks-assets.py') @stageArgs
    if ($LASTEXITCODE) { throw "Backpack release asset staging failed ($LASTEXITCODE)" }
    $packArgs = @{
        Crate = 'sophisticated-backpacks'
        AssetPack = $assetPack
        IncludeRegistryMappings = $true
        IncludeStructureTemplates = $true
        Release = $Release
    }
    if ($OutDir) { $packArgs.OutDir = $OutDir }
    if ($SleepingPreviewJar) {
        # The verified preview stage supplies this exact descriptor. Keep the
        # checked-in stock model for every other packaging path.
        $packArgs.ReplaceItemDefinitions = @(
            'assets/sophisticatedbackpacks/moddedmc/item_definitions/sleeping_bag_preview.json'
        )
    }
    & (Join-Path $PSScriptRoot 'pack-mod.ps1') @packArgs
} finally {
    if (Test-Path -LiteralPath $assetPack) {
        Remove-Item -LiteralPath $assetPack
    }
}
