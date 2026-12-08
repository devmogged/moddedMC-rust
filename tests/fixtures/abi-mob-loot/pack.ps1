$ErrorActionPreference = 'Stop'
$root = (Resolve-Path (Join-Path $PSScriptRoot '..\..\..')).Path
$manifest = Join-Path $PSScriptRoot 'Cargo.toml'
if (!$env:CARGO_TARGET_DIR) { $env:CARGO_TARGET_DIR = Join-Path $root 'target' }
cargo build --locked --release --manifest-path $manifest
if ($LASTEXITCODE) { throw "fixture build failed ($LASTEXITCODE)" }
$library = Join-Path $env:CARGO_TARGET_DIR 'release\abi_mob_loot.dll'
$loot = Join-Path $PSScriptRoot 'resources\data\abi_mob_loot\loot_tables\entities\drop.json'
$outDir = Join-Path $root 'target\mods'
New-Item -ItemType Directory -Force $outDir | Out-Null
$out = Join-Path $outDir 'abi-mob-loot.mmc'
Remove-Item -LiteralPath $out -ErrorAction SilentlyContinue
Add-Type -AssemblyName System.IO.Compression,System.IO.Compression.FileSystem
$zip = [IO.Compression.ZipFile]::Open($out, 'Create')
try {
    $entry = $zip.CreateEntry('mod.json').Open()
    $bytes = [Text.Encoding]::UTF8.GetBytes('{"id":"abi_mob_loot","version":"0.1.0","abi":1}')
    $entry.Write($bytes, 0, $bytes.Length)
    $entry.Dispose()
    [IO.Compression.ZipFileExtensions]::CreateEntryFromFile($zip, $library, 'windows-x86_64.dll') | Out-Null
    [IO.Compression.ZipFileExtensions]::CreateEntryFromFile($zip, $loot, 'data/abi_mob_loot/loot_tables/entities/drop.json') | Out-Null
} finally { $zip.Dispose() }
Write-Host "packed $out"
