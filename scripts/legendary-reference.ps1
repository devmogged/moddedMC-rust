# Use as --client-launcher for the isolated Legendary Monsters oracle.
param(
    [Parameter(Mandatory)] [string]$RunDir,
    [int]$Port,
    [string]$Username,
    [string]$OracleDir,
    [switch]$Uncapped,
    [switch]$PrepareOnly,
    [switch]$BootstrapSmoke
)
$ErrorActionPreference = 'Stop'
& (Join-Path $PSScriptRoot 'reference-client.ps1') -Release legendary_monsters @PSBoundParameters
exit $LASTEXITCODE
