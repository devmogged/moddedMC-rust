param(
    [string] $NatureJar,
    [string] $ExplorerJar,
    [string] $OutDir,
    [Parameter(Mandatory)] [switch] $Authorized
)
$ErrorActionPreference = 'Stop'
if (!$Authorized) { throw 'Original Compass assets require permission.' }
$root = Split-Path $PSScriptRoot -Parent
$common = git -C $root rev-parse --path-format=absolute --git-common-dir
if ($LASTEXITCODE) { throw 'Could not locate shared cache' }
$cache = Join-Path (Split-Path $common -Parent) 'cache'
if (!$NatureJar) { $NatureJar = Join-Path $cache 'NaturesCompass-26.3-3.3.1-neoforge.jar' }
if (!$ExplorerJar) { $ExplorerJar = Join-Path $cache 'ExplorersCompass-26.3-3.3.2-neoforge.jar' }
$staged = Join-Path $root 'target/compasses-release-assets.zip'
python "$PSScriptRoot/stage-compasses-assets.py" $NatureJar $ExplorerJar $staged --authorized
if ($LASTEXITCODE) { throw 'Could not stage Compass release assets' }
& "$PSScriptRoot/pack-mod.ps1" -Crate compasses -OutDir $OutDir -AssetPack $staged
