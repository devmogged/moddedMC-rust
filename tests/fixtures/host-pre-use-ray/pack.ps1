param(
    [Parameter(Mandatory)] [string]$Library,
    [Parameter(Mandatory)] [string]$ForeignLibrary,
    [Parameter(Mandatory)] [string]$OutDir
)
$ErrorActionPreference = 'Stop'
New-Item -ItemType Directory -Force $OutDir | Out-Null
$OutDir = (Resolve-Path -LiteralPath $OutDir).Path
Add-Type -AssemblyName System.IO.Compression, System.IO.Compression.FileSystem
$arch = @{ AMD64 = 'x86_64'; ARM64 = 'aarch64' }[$env:PROCESSOR_ARCHITECTURE]
foreach ($fixture in @(
    @{ id = 'abi_pre_use_ray'; library = $Library },
    @{ id = 'abi_ray_foreign'; library = $ForeignLibrary }
)) {
    $source = (Resolve-Path -LiteralPath $fixture.library).Path
    $out = Join-Path $OutDir "$($fixture.id).mmc"
    $temp = "$out.$([Guid]::NewGuid()).tmp"
    $zip = [IO.Compression.ZipFile]::Open($temp, 'Create')
    try {
        $stream = $zip.CreateEntry('mod.json').Open()
        try {
            $bytes = [Text.Encoding]::UTF8.GetBytes((@{ id = $fixture.id; version = '0.1.0'; abi = 1 } | ConvertTo-Json -Compress))
            $stream.Write($bytes, 0, $bytes.Length)
        } finally { $stream.Dispose() }
        [IO.Compression.ZipFileExtensions]::CreateEntryFromFile($zip, $source, "windows-$arch.dll") | Out-Null
    } finally { $zip.Dispose() }
    Move-Item -LiteralPath $temp -Destination $out -Force
    Write-Host $out
}
