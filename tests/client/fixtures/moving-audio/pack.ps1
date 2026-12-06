# Package the test DLL. Supply the approved Saints Dragons MMC separately for sound assets.
param([Parameter(Mandatory)] [string] $Library, [Parameter(Mandatory)] [string] $OutDir)
$ErrorActionPreference = 'Stop'
$libraryPath = (Resolve-Path -LiteralPath $Library).Path
$root = [IO.Path]::GetFullPath((Join-Path $PSScriptRoot '..\..\..\..'))
$abi = [regex]::Match((Get-Content -Raw -LiteralPath (Join-Path $root 'api\src\abi.rs')), 'ABI_VERSION: u32 = (\d+)').Groups[1].Value
if (!$abi -or $env:PROCESSOR_ARCHITECTURE -ne 'AMD64') { throw 'Expected Windows x64 ABI' }
if (Test-Path -LiteralPath $OutDir) { throw 'Use a fresh fixture directory' }
New-Item -ItemType Directory -Path $OutDir | Out-Null
Add-Type -AssemblyName System.IO.Compression, System.IO.Compression.FileSystem
$zip = [IO.Compression.ZipFile]::Open((Join-Path $OutDir 'moving_audio_probe.mmc'), 'Create')
try {
    $manifest = @{ id = 'moving_audio_probe'; version = '0.1.0'; abi = [int]$abi } | ConvertTo-Json -Compress
    $stream = $zip.CreateEntry('mod.json').Open()
    try {
        $bytes = [Text.Encoding]::UTF8.GetBytes($manifest)
        $stream.Write($bytes, 0, $bytes.Length)
    } finally { $stream.Dispose() }
    [IO.Compression.ZipFileExtensions]::CreateEntryFromFile($zip, $libraryPath, 'windows-x86_64.dll') | Out-Null
} finally { $zip.Dispose() }
Write-Output $OutDir
