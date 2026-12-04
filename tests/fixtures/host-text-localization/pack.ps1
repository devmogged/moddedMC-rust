# Package the probe with its actual shipped language asset.
param(
    [Parameter(Mandatory)] [string]$Library,
    [Parameter(Mandatory)] [string]$OutDir
)
$ErrorActionPreference = 'Stop'
$Library = (Resolve-Path -LiteralPath $Library).Path
New-Item -ItemType Directory -Force $OutDir | Out-Null
$OutDir = (Resolve-Path -LiteralPath $OutDir).Path
$out = Join-Path $OutDir 'localization_probe.mmc'
$temp = "$out.$([Guid]::NewGuid()).tmp"
Add-Type -AssemblyName System.IO.Compression, System.IO.Compression.FileSystem
$zip = [IO.Compression.ZipFile]::Open($temp, 'Create')
try {
    $stream = $zip.CreateEntry('mod.json').Open()
    try {
        $bytes = [Text.Encoding]::UTF8.GetBytes('{"id":"localization_probe","version":"0.1.0","abi":1}')
        $stream.Write($bytes, 0, $bytes.Length)
    } finally { $stream.Dispose() }
    $arch = @{ AMD64 = 'x86_64'; ARM64 = 'aarch64' }[$env:PROCESSOR_ARCHITECTURE]
    [IO.Compression.ZipFileExtensions]::CreateEntryFromFile($zip, $Library, "windows-$arch.dll") | Out-Null
    $asset = Join-Path $PSScriptRoot 'assets/localization_probe/lang/en_us.json'
    [IO.Compression.ZipFileExtensions]::CreateEntryFromFile($zip, $asset, 'assets/localization_probe/lang/en_us.json') | Out-Null
} finally { $zip.Dispose() }
Move-Item -LiteralPath $temp -Destination $out -Force
Write-Host $out
