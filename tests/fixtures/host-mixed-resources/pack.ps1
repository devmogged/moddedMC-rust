param(
    [Parameter(Mandatory)] [string]$Library,
    [Parameter(Mandatory)] [string]$OutDir
)
$ErrorActionPreference = 'Stop'
$Library = (Resolve-Path -LiteralPath $Library).Path
New-Item -ItemType Directory -Force $OutDir | Out-Null
$OutDir = (Resolve-Path -LiteralPath $OutDir).Path
$out = Join-Path $OutDir 'mixed_resource_probe.mmc'
$temp = "$out.$([Guid]::NewGuid()).tmp"
Add-Type -AssemblyName System.IO.Compression, System.IO.Compression.FileSystem
$zip = [IO.Compression.ZipFile]::Open($temp, 'Create')
try {
    $stream = $zip.CreateEntry('mod.json').Open()
    try {
        $bytes = [Text.Encoding]::UTF8.GetBytes('{"id":"mixed_resource_probe","version":"0.1.0","abi":1}')
        $stream.Write($bytes, 0, $bytes.Length)
    } finally { $stream.Dispose() }
    $arch = @{ X64 = 'x86_64'; Arm64 = 'aarch64' }[[Runtime.InteropServices.RuntimeInformation]::ProcessArchitecture.ToString()]
    if (-not $arch) { throw 'Unsupported fixture CPU architecture' }
    $entry = if ([Runtime.InteropServices.RuntimeInformation]::IsOSPlatform([Runtime.InteropServices.OSPlatform]::Windows)) {
        "windows-$arch.dll"
    } elseif ([Runtime.InteropServices.RuntimeInformation]::IsOSPlatform([Runtime.InteropServices.OSPlatform]::Linux)) {
        "linux-$arch.so"
    } else { throw 'Unsupported fixture operating system' }
    [IO.Compression.ZipFileExtensions]::CreateEntryFromFile($zip, $Library, $entry) | Out-Null
} finally { $zip.Dispose() }
Move-Item -LiteralPath $temp -Destination $out -Force
Write-Host $out
