# Package the 0.9.88 Rust port and its approved visual and audio assets in one local .mmc.
param(
    [Parameter(Mandatory)] [string] $Jar,
    [string] $OutDir
)
$ErrorActionPreference = 'Stop'
$assetPack = & "$PSScriptRoot/stage-cindervane-pack.ps1" -Jar $Jar -AllDragons
$serverAssets = @{
    'assets/saintsdragons/geckolib/models/entity/ignivorus/ignivorus.geo.json' = 'data/saintsdragons/collision_rig/geometry'
    'assets/saintsdragons/geckolib/animations/entity/ignivorus/ignivorus.animation.json' = 'data/saintsdragons/collision_rig/animations'
}
& "$PSScriptRoot/pack-mod.ps1" -Crate saints-dragons -OutDir $OutDir -AssetPack $assetPack -IncludeStructureTemplates -ServerAssetCopies $serverAssets -ReplaceGuiTextures @('assets/saintsdragons/textures/gui/dragon_inventory_gui.png') -Features original-assets
