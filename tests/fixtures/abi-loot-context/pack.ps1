# Coordinator: package the fixture for tests/scenarios/abi-loot-context.txt.
$ErrorActionPreference = 'Stop'
$root = (Resolve-Path (Join-Path $PSScriptRoot '..\..\..')).Path
$manifest = Join-Path $PSScriptRoot 'Cargo.toml'
$env:CARGO_TARGET_DIR = Join-Path $root 'target'
cargo build --manifest-path $manifest
if ($LASTEXITCODE) { throw "fixture build failed ($LASTEXITCODE)" }
$library = Join-Path $root 'target\debug\abi_loot_context.dll'
$outDir = Join-Path $root 'target\mods'
New-Item -ItemType Directory -Force $outDir | Out-Null
$out = Join-Path $outDir 'abi-loot-context.mmc'
Remove-Item -LiteralPath $out -ErrorAction SilentlyContinue
Add-Type -AssemblyName System.IO.Compression,System.IO.Compression.FileSystem
$zip = [IO.Compression.ZipFile]::Open($out, 'Create')
try {
    $entry = $zip.CreateEntry('mod.json').Open()
    $bytes = [Text.Encoding]::UTF8.GetBytes('{"id":"abi-loot-context","version":"0.1.0","abi":1}')
    $entry.Write($bytes, 0, $bytes.Length)
    $entry.Dispose()
    [IO.Compression.ZipFileExtensions]::CreateEntryFromFile($zip, $library, 'windows-x86_64.dll') | Out-Null
} finally { $zip.Dispose() }
