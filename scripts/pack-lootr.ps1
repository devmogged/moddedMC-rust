param(
    [string] $ReleaseJar,
    [string] $OutDir,
    [Parameter(Mandatory)] [switch] $Authorized
)
$ErrorActionPreference = 'Stop'
if (!$Authorized) { throw 'Original Lootr assets require permission.' }
$root = Split-Path $PSScriptRoot -Parent
if (!$ReleaseJar) {
    $common = git -C $root rev-parse --path-format=absolute --git-common-dir
    if ($LASTEXITCODE) { throw 'Could not locate shared cache' }
    $ReleaseJar = Join-Path (Split-Path $common -Parent) 'cache/corpus/lootr-fabric-26.3-1.25.42.124.jar'
}
$staged = Join-Path $root 'target/lootr-release-assets.zip'
python "$PSScriptRoot/stage-lootr-assets.py" $ReleaseJar $staged --authorized
if ($LASTEXITCODE) { throw 'Could not stage Lootr release assets' }
$chestDefinitions = @('chest', 'trapped_chest', 'copper_chest', 'exposed_copper_chest', 'weathered_copper_chest', 'oxidized_copper_chest' | ForEach-Object { "assets/lootr/moddedmc/item_definitions/$_.json" })
& "$PSScriptRoot/pack-mod.ps1" -Crate lootr -OutDir $OutDir -AssetPack $staged -Features original-assets -ReplaceItemDefinitions $chestDefinitions
