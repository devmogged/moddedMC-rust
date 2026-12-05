# Package the built probe and the same recipes and tags used by the server scenario.
param(
    [Parameter(Mandatory)] [string]$Library,
    [Parameter(Mandatory)] [string]$OutDir
)
$ErrorActionPreference = 'Stop'
$Library = (Resolve-Path -LiteralPath $Library).Path
New-Item -ItemType Directory -Force $OutDir | Out-Null
$OutDir = (Resolve-Path -LiteralPath $OutDir).Path
$out = Join-Path $OutDir 'placement_probe.mmc'
$temp = "$out.$([Guid]::NewGuid()).tmp"
Add-Type -AssemblyName System.IO.Compression, System.IO.Compression.FileSystem
$zip = [IO.Compression.ZipFile]::Open($temp, 'Create')
try {
    $stream = $zip.CreateEntry('mod.json').Open()
    try {
        $bytes = [Text.Encoding]::UTF8.GetBytes('{"id":"placement_probe","version":"0.1.0","abi":1}')
        $stream.Write($bytes, 0, $bytes.Length)
    } finally { $stream.Dispose() }
    $arch = @{ AMD64 = 'x86_64'; ARM64 = 'aarch64' }[$env:PROCESSOR_ARCHITECTURE]
    [IO.Compression.ZipFileExtensions]::CreateEntryFromFile($zip, $Library, "windows-$arch.dll") | Out-Null
    $data = Join-Path $PSScriptRoot 'datapack\data'
    Get-ChildItem -LiteralPath $data -Recurse -File | ForEach-Object {
        $name = 'data/' + $_.FullName.Substring($data.Length + 1).Replace('\', '/')
        [IO.Compression.ZipFileExtensions]::CreateEntryFromFile($zip, $_.FullName, $name) | Out-Null
    }
} finally { $zip.Dispose() }
Move-Item -LiteralPath $temp -Destination $out -Force
Write-Host $out
