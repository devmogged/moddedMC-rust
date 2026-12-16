param([string] $OutDir, [string] $Library)
$ErrorActionPreference = 'Stop'
$root = (Resolve-Path (Join-Path $PSScriptRoot '../../..')).Path
if (!$OutDir) { $OutDir = Join-Path $root 'target/mods' }
if (!$env:CARGO_TARGET_DIR) { $env:CARGO_TARGET_DIR = Join-Path $root 'target' }
$env:PATH = "$env:USERPROFILE/.cargo/bin;$env:PATH"
if (!$Library) {
    cargo build --profile pack -p lootr-team-fixture --manifest-path (Join-Path $PSScriptRoot 'Cargo.toml')
    if ($LASTEXITCODE) { throw "Could not build Lootr team fixture" }
    $Library = Join-Path $env:CARGO_TARGET_DIR 'pack/lootr_team_fixture.dll'
}
Add-Type -AssemblyName System.IO.Compression,System.IO.Compression.FileSystem
New-Item -ItemType Directory -Force $OutDir | Out-Null
$out = Join-Path (Resolve-Path $OutDir).Path 'lootr_team_fixture.mmc'
$scratch = "$out.$([Guid]::NewGuid()).tmp"
$zip = [IO.Compression.ZipFile]::Open($scratch, 'Create')
try {
    $entry = $zip.CreateEntry('mod.json').Open()
    $json = '{"id":"lootr_team_fixture","version":"0.1.0","abi":1,"dependencies":["lootr"]}'
    $bytes = [Text.Encoding]::UTF8.GetBytes($json)
    $entry.Write($bytes, 0, $bytes.Length)
    $entry.Dispose()
    [IO.Compression.ZipFileExtensions]::CreateEntryFromFile($zip, $library, 'windows-x86_64.dll') | Out-Null
} finally { $zip.Dispose() }
Move-Item -LiteralPath $scratch -Destination $out -Force
Write-Output "packed $out"
