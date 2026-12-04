# Build and package each independent fixture under the repository build gate.
$ErrorActionPreference = 'Stop'
$root = (Resolve-Path (Join-Path $PSScriptRoot '..\..\..')).Path
if (-not $env:CARGO_TARGET_DIR) { $env:CARGO_TARGET_DIR = Join-Path $root 'target' }
$manifest = Join-Path $PSScriptRoot 'Cargo.toml'
$library = Join-Path $env:CARGO_TARGET_DIR 'debug\abi_external_nbt.dll'
$outDir = Join-Path $root 'target\mods'
New-Item -ItemType Directory -Force $outDir | Out-Null
Add-Type -AssemblyName System.IO.Compression,System.IO.Compression.FileSystem
$abi = [regex]::Match((Get-Content (Join-Path $root 'api\src\abi.rs') -Raw), 'ABI_VERSION: u32 = (\d+)').Groups[1].Value
function Pack-Fixture([string]$id, [string[]]$features) {
    cargo build --locked --manifest-path $manifest @features
    if ($LASTEXITCODE) { throw "fixture build failed ($LASTEXITCODE)" }
    $out = Join-Path $outDir "$id.mmc"
    $scratch = "$out.$([Guid]::NewGuid()).tmp"
    $zip = [IO.Compression.ZipFile]::Open($scratch, 'Create')
    try {
        $entry = $zip.CreateEntry('mod.json').Open()
        $meta = @{id = $id; version = '0.1.0'; abi = [int]$abi} | ConvertTo-Json -Compress
        $bytes = [Text.Encoding]::UTF8.GetBytes($meta)
        $entry.Write($bytes, 0, $bytes.Length)
        $entry.Dispose()
        [IO.Compression.ZipFileExtensions]::CreateEntryFromFile($zip, $library, 'windows-x86_64.dll') | Out-Null
        $zip.Dispose()
        if ([IO.File]::Exists($out)) { [IO.File]::Replace($scratch, $out, [NullString]::Value) }
        else { [IO.File]::Move($scratch, $out) }
    } finally {
        $zip.Dispose()
        if ([IO.File]::Exists($scratch)) { [IO.File]::Delete($scratch) }
    }
    Write-Host "packed $out"
}
Pack-Fixture 'abi_nbt' @()
Pack-Fixture 'abi_nbt_legacy' @('--features', 'legacy')
