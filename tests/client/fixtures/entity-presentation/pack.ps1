# Package the test DLL, the exact release assets, and an original layered model.
param([Parameter(Mandatory)][string] $Library, [Parameter(Mandatory)][string] $AssetPack)
$ErrorActionPreference = 'Stop'
$library = (Resolve-Path -LiteralPath $Library).Path
$assets = (Resolve-Path -LiteralPath $AssetPack).Path
$root = [IO.Path]::GetFullPath((Join-Path $PSScriptRoot '..\..\..\..'))
$abi = [regex]::Match((Get-Content (Join-Path $root 'api\src\abi.rs') -Raw), 'ABI_VERSION: u32 = (\d+)').Groups[1].Value
if (!$abi -or $env:PROCESSOR_ARCHITECTURE -ne 'AMD64') { throw 'Expected Windows x64 ABI' }
$parent = Join-Path $root 'cache'
if (!(Test-Path -LiteralPath $parent)) { New-Item -ItemType Directory -Path $parent | Out-Null }
if ((Get-Item -LiteralPath $parent).Attributes -band [IO.FileAttributes]::ReparsePoint) { throw 'Unsafe cache' }
$out = Join-Path $parent "entity-presentation-$([Guid]::NewGuid().ToString('N'))"
New-Item -ItemType Directory -Path $out | Out-Null
Add-Type -AssemblyName System.IO.Compression, System.IO.Compression.FileSystem
$source = [IO.Compression.ZipFile]::OpenRead($assets)
$zip = [IO.Compression.ZipFile]::Open((Join-Path $out 'entity_presentation_probe.mmc'), 'Create')
try {
    $manifest = @{ id = 'entity_presentation_probe'; version = '0.1.0'; abi = [int]$abi } | ConvertTo-Json -Compress
    $stream = $zip.CreateEntry('mod.json').Open()
    try {
        $bytes = [Text.Encoding]::UTF8.GetBytes($manifest)
        $stream.Write($bytes, 0, $bytes.Length)
    } finally { $stream.Dispose() }
    [IO.Compression.ZipFileExtensions]::CreateEntryFromFile($zip, $library, 'windows-x86_64.dll') | Out-Null
    foreach ($name in 'assets/alexsmobs/moddedmc/mob_models/rattlesnake.json', 'assets/alexsmobs/textures/entity/rattlesnake.png') {
        $entry = $source.GetEntry($name)
        if (!$entry) { throw "Required release asset missing: $name" }
        $inputStream = $entry.Open()
        $outputStream = $zip.CreateEntry($name).Open()
        try { $inputStream.CopyTo($outputStream) } finally { $outputStream.Dispose(); $inputStream.Dispose() }
    }
    [IO.Compression.ZipFileExtensions]::CreateEntryFromFile($zip, (Join-Path $PSScriptRoot 'colony.json'), 'assets/entity_presentation_probe/moddedmc/mob_models/colony.json') | Out-Null
    Add-Type -AssemblyName System.Drawing
    foreach ($texture in @(
        @{ name = 'base'; color = [Drawing.Color]::FromArgb(255, 61, 72, 95) },
        @{ name = 'eyes'; color = [Drawing.Color]::FromArgb(255, 255, 226, 35) },
        @{ name = 'gel'; color = [Drawing.Color]::FromArgb(100, 30, 186, 220) }
    )) {
        $bitmap = New-Object Drawing.Bitmap(32, 32)
        $graphics = [Drawing.Graphics]::FromImage($bitmap)
        $buffer = New-Object IO.MemoryStream
        $stream = $zip.CreateEntry("assets/entity_presentation_probe/textures/entity/$($texture.name).png").Open()
        try {
            $graphics.Clear($texture.color)
            $bitmap.Save($buffer, [Drawing.Imaging.ImageFormat]::Png)
            $buffer.Position = 0
            $buffer.CopyTo($stream)
        } finally {
            $stream.Dispose(); $buffer.Dispose(); $graphics.Dispose(); $bitmap.Dispose()
        }
    }
} finally { $zip.Dispose(); $source.Dispose() }
Write-Output $out
