# Package the fixture DLL already built through the shared build gate.
param(
    [Parameter(Mandatory)] [string]$Library,
    [Parameter(Mandatory)] [string]$OutDir
)
$ErrorActionPreference = 'Stop'
$Library = (Resolve-Path -LiteralPath $Library).Path
New-Item -ItemType Directory -Force $OutDir | Out-Null
$OutDir = (Resolve-Path -LiteralPath $OutDir).Path
$out = Join-Path $OutDir 'abi_outline.mmc'
$temp = "$out.$([Guid]::NewGuid()).tmp"
Add-Type -AssemblyName System.IO.Compression, System.IO.Compression.FileSystem
$zip = [IO.Compression.ZipFile]::Open($temp, 'Create')
try {
    $stream = $zip.CreateEntry('mod.json').Open()
    try {
        $bytes = [Text.Encoding]::UTF8.GetBytes('{"id":"abi_outline","version":"0.1.0","abi":1}')
        $stream.Write($bytes, 0, $bytes.Length)
    } finally { $stream.Dispose() }
    $arch = @{ AMD64 = 'x86_64'; ARM64 = 'aarch64' }[$env:PROCESSOR_ARCHITECTURE]
    [IO.Compression.ZipFileExtensions]::CreateEntryFromFile($zip, $Library, "windows-$arch.dll") | Out-Null
} finally { $zip.Dispose() }
Move-Item -LiteralPath $temp -Destination $out -Force
Write-Host $out
