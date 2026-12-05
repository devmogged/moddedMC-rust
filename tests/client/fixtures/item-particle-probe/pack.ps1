param([Parameter(Mandatory)] [string]$Library, [Parameter(Mandatory)] [string]$OutDir)
$ErrorActionPreference = 'Stop'
$libraryPath = (Resolve-Path -LiteralPath $Library).Path
if ($env:PROCESSOR_ARCHITECTURE -ne 'AMD64') { throw 'Fixture requires Windows x64' }
if (Test-Path -LiteralPath $OutDir) { throw 'Use a fresh fixture directory' }
New-Item -ItemType Directory -Path $OutDir | Out-Null
Add-Type -AssemblyName System.IO.Compression, System.IO.Compression.FileSystem
$zip = [IO.Compression.ZipFile]::Open((Join-Path $OutDir 'abi_item_particles.mmc'), 'Create')
function Write-Entry($name, $value) {
    $stream = $zip.CreateEntry($name).Open()
    try {
        $bytes = [Text.Encoding]::UTF8.GetBytes($value)
        $stream.Write($bytes, 0, $bytes.Length)
    } finally { $stream.Dispose() }
}
try {
    Write-Entry 'mod.json' '{"id":"abi_item_particles","version":"0.1.0","abi":1}'
    [IO.Compression.ZipFileExtensions]::CreateEntryFromFile($zip, $libraryPath, 'windows-x86_64.dll') | Out-Null
    Write-Entry 'assets/abi_item_particles/models/item/emerald_probe.json' '{"parent":"minecraft:item/generated","textures":{"layer0":"minecraft:item/emerald"}}'
} finally { $zip.Dispose() }
