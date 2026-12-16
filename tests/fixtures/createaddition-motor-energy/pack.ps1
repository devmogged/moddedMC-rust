param([string] $Library, [string] $OutDir)
$ErrorActionPreference = 'Stop'
$root = (Resolve-Path (Join-Path $PSScriptRoot '..\..\..')).Path
if (!$env:CARGO_TARGET_DIR) { $env:CARGO_TARGET_DIR = Join-Path $root 'target' }
if (!$Library) {
    cargo build --profile dev --manifest-path (Join-Path $PSScriptRoot 'Cargo.toml')
    if ($LASTEXITCODE) { exit $LASTEXITCODE }
    $Library = Join-Path $env:CARGO_TARGET_DIR 'debug\createaddition_motor_energy_fixture.dll'
}
Add-Type -AssemblyName System.IO.Compression,System.IO.Compression.FileSystem
if (!$OutDir) { $OutDir = Join-Path $root 'target\mods' }
New-Item -ItemType Directory -Force $OutDir | Out-Null
$out = Join-Path $OutDir 'createaddition_motor_energy_fixture.mmc'
if (Test-Path -LiteralPath $out) { Remove-Item -LiteralPath $out -Force }
$zip = [IO.Compression.ZipFile]::Open($out, 'Create')
try {
    $stream = $zip.CreateEntry('mod.json').Open()
    $bytes = [Text.Encoding]::UTF8.GetBytes('{"id":"createaddition_motor_energy_fixture","version":"0.1.0","abi":1,"dependencies":["createaddition"]}')
    $stream.Write($bytes, 0, $bytes.Length)
    $stream.Dispose()
    [IO.Compression.ZipFileExtensions]::CreateEntryFromFile($zip, $Library, 'windows-x86_64.dll') | Out-Null
} finally { $zip.Dispose() }
Write-Host "packed $out"
