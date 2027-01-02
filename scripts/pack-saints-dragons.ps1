# Package the 1.0.0c Rust port and its approved visual and audio assets in one local .mmc.
param(
    [Parameter(Mandatory)] [string] $Jar,
    [string] $OutDir,
    [string] $ReleaseSource,
    [string] $LegacyClient
)
$ErrorActionPreference = 'Stop'
if (!$LegacyClient) { $LegacyClient = Join-Path (Split-Path (Resolve-Path -LiteralPath $Jar).Path -Parent) 'minecraft-1.20.1-client.jar' }
$assetPack = & "$PSScriptRoot/stage-cindervane-pack.ps1" -Jar $Jar -AllDragons -ReleaseSource $ReleaseSource -LegacyClient $LegacyClient
$serverAssets = @{
    'assets/saintsdragons/geckolib/models/entity/ignivorus/ignivorus.geo.json' = 'data/saintsdragons/collision_rig/geometry'
    'assets/saintsdragons/geckolib/animations/entity/ignivorus/ignivorus.animation.json' = 'data/saintsdragons/collision_rig/animations'
}
# Original, optional Starcatcher registry metadata only; no provider or minigame is installed by this port.
$originalData = @{
    'data/saintsdragons/starcatcher/fish/moop_fish.json' = '5e25c7f16361f9dd0e0408054224443c278b3a5cac6c4ec64ab572b10e414347'
    'data/starcatcher/tags/starcatcher/fish/common_entries.json' = '538f990171579362a3bd94bf40da51d6390c1b92b4742fd81bae7aee3582b55c'
}
& "$PSScriptRoot/pack-mod.ps1" -Crate saints-dragons -DataJar $Jar -OriginalData $originalData -OutDir $OutDir -AssetPack $assetPack -IncludeStructureTemplates -ServerAssetCopies $serverAssets -ReplaceGuiTextures @('assets/saintsdragons/textures/gui/dragon_inventory_gui.png') -Features original-assets
