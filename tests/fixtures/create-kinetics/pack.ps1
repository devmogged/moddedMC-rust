# Builds independently linked Create and fixture DLLs into the caller's isolated
# target; outputs scenario packages in this worktree only.
param([string]$CreateAssets, [string]$AdditionsAssets, [ValidateSet('pack','dev')][string]$Profile = 'pack', [switch]$SkipBuild, [switch]$FixtureOnly, [switch]$WithAdditions,
    [string]$Library, [string]$OutDir)
$ErrorActionPreference = 'Stop'
$root = (Resolve-Path (Join-Path $PSScriptRoot '..\..\..')).Path
if ($Library) {
    if ($WithAdditions) { throw 'A supplied library packages only the fixture' }
    $SkipBuild = $true
    $FixtureOnly = $true
} elseif (!$env:CARGO_TARGET_DIR) { throw 'Set the isolated CARGO_TARGET_DIR before building' }
$profileConfig = Join-Path $PSScriptRoot '../pack-profile.toml'
if (!$SkipBuild) {
    Push-Location $root
    try {
        if (!$FixtureOnly) {
            cargo --config $profileConfig build --profile $Profile -p create
            if ($LASTEXITCODE) { throw 'Create build failed' }
        }
        cargo --config $profileConfig build --profile $Profile --manifest-path (Join-Path $PSScriptRoot 'Cargo.toml')
        if ($LASTEXITCODE) { throw 'Fixture build failed' }
        if ($WithAdditions) {
            cargo --config $profileConfig build --profile $Profile -p createaddition
            if ($LASTEXITCODE) { throw 'Additions build failed' }
        }
    } finally { Pop-Location }
}
$profileDir = if ($Profile -eq 'dev') { 'debug' } else { 'pack' }

Add-Type -AssemblyName System.IO.Compression,System.IO.Compression.FileSystem
$dir = if ($OutDir) { $OutDir } else { Join-Path $root 'target\mods' }
New-Item -ItemType Directory -Force $dir | Out-Null
$ids = @('kinetic_fixture')
if (!$FixtureOnly) { $ids = @('create') + $ids }
if ($WithAdditions) { $ids += 'createaddition' }
foreach ($id in $ids) {
    $metadata = @{ id = $id; version = '0.1.0'; abi = 1 }
    if ($id -ne 'create') { $metadata.dependencies = @('create') }
    $json = $metadata | ConvertTo-Json -Compress
    $out = Join-Path $dir "$id.mmc"
    if (Test-Path -LiteralPath $out) { Remove-Item -LiteralPath $out -Force }
    $zip = [IO.Compression.ZipFile]::Open($out, 'Create')
    try {
        $entry = $zip.CreateEntry('mod.json').Open()
        $bytes = [Text.Encoding]::UTF8.GetBytes($json)
        $entry.Write($bytes, 0, $bytes.Length)
        $entry.Dispose()
        $dll = if ($Library) { $Library } else { Join-Path $env:CARGO_TARGET_DIR "$profileDir\$id.dll" }
        [IO.Compression.ZipFileExtensions]::CreateEntryFromFile($zip, $dll, 'windows-x86_64.dll') | Out-Null
        if ($id -in @('create','createaddition')) {
            $names = [Collections.Generic.HashSet[string]]::new([StringComparer]::Ordinal)
            foreach ($folder in 'data', 'assets') {
                $resources = Join-Path $root "mods\$id\resources\$folder"
                if (!(Test-Path -LiteralPath $resources)) { continue }
                Get-ChildItem -LiteralPath $resources -Recurse -File | ForEach-Object {
                    $name = "$folder/" + $_.FullName.Substring($resources.Length + 1).Replace('\', '/')
                    [void]$names.Add($name)
                    [IO.Compression.ZipFileExtensions]::CreateEntryFromFile($zip, $_.FullName, $name) | Out-Null
                }
            }
            $assetPath = if ($id -eq 'create') { $CreateAssets } else { $AdditionsAssets }
            if ($assetPath) {
                $assets = [IO.Compression.ZipFile]::OpenRead((Resolve-Path -LiteralPath $assetPath).Path)
                try {
                    foreach ($asset in $assets.Entries) {
                        if (!$asset.Name -or !$asset.FullName.StartsWith('assets/') -or !$names.Add($asset.FullName)) { continue }
                        $assetStream = $asset.Open()
                        $outStream = $zip.CreateEntry($asset.FullName).Open()
                        try { $assetStream.CopyTo($outStream) } finally { $assetStream.Dispose(); $outStream.Dispose() }
                    }
                } finally { $assets.Dispose() }
            }
        }
    } finally { $zip.Dispose() }
    Write-Output "packed $out"
}
