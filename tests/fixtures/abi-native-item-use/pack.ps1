param(
    [Parameter(Mandatory)] [string]$Library,
    [Parameter(Mandatory)] [string]$OutDir
)
$ErrorActionPreference = 'Stop'
$source = (Resolve-Path -LiteralPath $Library).Path
New-Item -ItemType Directory -Force $OutDir | Out-Null
$out = Join-Path (Resolve-Path -LiteralPath $OutDir).Path 'abi_native_item_use.mmc'
$temp = "$out.$([Guid]::NewGuid()).tmp"
Add-Type -AssemblyName System.IO.Compression, System.IO.Compression.FileSystem
$arch = @{ AMD64 = 'x86_64'; ARM64 = 'aarch64' }[$env:PROCESSOR_ARCHITECTURE]
if (!$arch) { throw 'Unsupported fixture architecture' }
$zip = [IO.Compression.ZipFile]::Open($temp, 'Create')
try {
    $stream = $zip.CreateEntry('mod.json').Open()
    try {
        $bytes = [Text.Encoding]::UTF8.GetBytes('{"id":"abi_native_item_use","version":"0.1.0","abi":1}')
        $stream.Write($bytes, 0, $bytes.Length)
    } finally { $stream.Dispose() }
    [IO.Compression.ZipFileExtensions]::CreateEntryFromFile($zip, $source, "windows-$arch.dll") | Out-Null
} finally { $zip.Dispose() }
Move-Item -LiteralPath $temp -Destination $out -Force
Write-Host $out
