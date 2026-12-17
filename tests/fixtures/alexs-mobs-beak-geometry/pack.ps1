param(
    [Parameter(Mandatory)] [string] $Library,
    [Parameter(Mandatory)] [string] $OutDir
)
$ErrorActionPreference = 'Stop'
$libraryPath = (Resolve-Path -LiteralPath $Library).Path
$arch = @{ X64 = 'x86_64'; Arm64 = 'aarch64' }["$([Runtime.InteropServices.RuntimeInformation]::OSArchitecture)"]
$platform = if ($IsLinux) { 'linux' } elseif ($IsMacOS) { 'macos' } elseif ($IsWindows) { 'windows' }
$extension = @{ linux = 'so'; macos = 'dylib'; windows = 'dll' }[$platform]
if (!$arch -or !$extension -or [IO.Path]::GetExtension($libraryPath) -cne ".$extension") {
    throw 'Expected the fixture library built for this runner'
}
New-Item -ItemType Directory -Force -Path $OutDir | Out-Null
$out = Join-Path (Resolve-Path -LiteralPath $OutDir).Path 'alexs-mobs-beak-geometry.mmc'
if (Test-Path -LiteralPath $out) { throw 'Use a fresh output directory' }
Add-Type -AssemblyName System.IO.Compression, System.IO.Compression.FileSystem
$zip = [IO.Compression.ZipFile]::Open($out, 'Create')
try {
    $entry = $zip.CreateEntry('mod.json').Open()
    try {
        $bytes = [Text.Encoding]::UTF8.GetBytes('{"id":"alexs-mobs-beak-geometry","version":"0.1.0","abi":1}')
        $entry.Write($bytes, 0, $bytes.Length)
    } finally { $entry.Dispose() }
    [IO.Compression.ZipFileExtensions]::CreateEntryFromFile($zip, $libraryPath, "$platform-$arch.$extension") | Out-Null
} finally { $zip.Dispose() }
Write-Host "packed $out"
