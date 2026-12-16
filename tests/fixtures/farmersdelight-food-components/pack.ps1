# Pack the fixture DLL from the assigned build cache; compilation uses the team build gate.
param([Parameter(Mandatory=$true)][string]$Library, [string]$OutDir)
$ErrorActionPreference = 'Stop'
$root = (Resolve-Path (Join-Path $PSScriptRoot '..\..\..')).Path
$libraryPath = (Resolve-Path -LiteralPath $Library).Path
if (!$OutDir) { $OutDir = Join-Path $root 'target\mods' }
New-Item -ItemType Directory -Force $outDir | Out-Null
$out = Join-Path $outDir 'farmersdelight-food-components-fixture.mmc'
Remove-Item -LiteralPath $out -ErrorAction SilentlyContinue
Add-Type -AssemblyName System.IO.Compression,System.IO.Compression.FileSystem
$zip = [IO.Compression.ZipFile]::Open($out, 'Create')
try {
    $entry = $zip.CreateEntry('mod.json').Open()
    try {
        $bytes = [Text.Encoding]::UTF8.GetBytes('{"id":"farmersdelight-food-components-fixture","version":"0.1.0","abi":1}')
        $entry.Write($bytes, 0, $bytes.Length)
    } finally { $entry.Dispose() }
    [IO.Compression.ZipFileExtensions]::CreateEntryFromFile($zip, $libraryPath, 'windows-x86_64.dll') | Out-Null
} finally { $zip.Dispose() }
Write-Host "packed $out"
