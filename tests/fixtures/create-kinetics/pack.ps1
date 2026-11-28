# Builds independently linked Create and fixture DLLs into the caller's isolated
# target; outputs scenario packages in this worktree only.
param([string]$CreateAssets)
$ErrorActionPreference = 'Stop'
$root = (Resolve-Path (Join-Path $PSScriptRoot '..\..\..')).Path
if (!$env:CARGO_TARGET_DIR) { throw 'Set the isolated CARGO_TARGET_DIR before building' }
$profile = Join-Path $PSScriptRoot 'pack-profile.toml'
Push-Location $root
try {
    cargo --config $profile build --profile pack -p create
    if ($LASTEXITCODE) { throw 'Create build failed' }
    cargo --config $profile build --profile pack --manifest-path (Join-Path $PSScriptRoot 'Cargo.toml')
    if ($LASTEXITCODE) { throw 'Fixture build failed' }
} finally { Pop-Location }

Add-Type -AssemblyName System.IO.Compression,System.IO.Compression.FileSystem
$dir = Join-Path $root 'target\mods'
New-Item -ItemType Directory -Force $dir | Out-Null
foreach ($id in 'create','kinetic_fixture') {
    $metadata = @{ id = $id; version = '0.1.0'; abi = 1 }
    if ($id -eq 'kinetic_fixture') { $metadata.dependencies = @('create') }
    $json = $metadata | ConvertTo-Json -Compress
    $out = Join-Path $dir "$id.mmc"
    if (Test-Path -LiteralPath $out) { Remove-Item -LiteralPath $out -Force }
    $zip = [IO.Compression.ZipFile]::Open($out, 'Create')
    try {
        $entry = $zip.CreateEntry('mod.json').Open()
        $bytes = [Text.Encoding]::UTF8.GetBytes($json)
        $entry.Write($bytes, 0, $bytes.Length)
        $entry.Dispose()
        $library = Join-Path $env:CARGO_TARGET_DIR "pack\$id.dll"
        [IO.Compression.ZipFileExtensions]::CreateEntryFromFile($zip, $library, 'windows-x86_64.dll') | Out-Null
        if ($id -eq 'create') {
            $names = [Collections.Generic.HashSet[string]]::new([StringComparer]::Ordinal)
            foreach ($folder in 'data', 'assets') {
                $resources = Join-Path $root "mods\create\resources\$folder"
                if (!(Test-Path -LiteralPath $resources)) { continue }
                Get-ChildItem -LiteralPath $resources -Recurse -File | ForEach-Object {
                    $name = "$folder/" + $_.FullName.Substring($resources.Length + 1).Replace('\', '/')
                    [void]$names.Add($name)
                    [IO.Compression.ZipFileExtensions]::CreateEntryFromFile($zip, $_.FullName, $name) | Out-Null
                }
            }
            if ($CreateAssets) {
                $assets = [IO.Compression.ZipFile]::OpenRead((Resolve-Path -LiteralPath $CreateAssets).Path)
                try {
                    foreach ($asset in $assets.Entries) {
                        if (!$asset.Name -or !$asset.FullName.StartsWith('assets/') -or !$names.Add($asset.FullName)) { continue }
                        $assetStream = $asset.Open()
                        $outStream = $zip.CreateEntry($asset.FullName).Open()
                        try { $assetStream.CopyTo($outStream) } finally { $assetStream.Dispose(); $outStream.Dispose() }
                    }
                } finally { $assets.Dispose() }
            }
        }
    } finally { $zip.Dispose() }
    Write-Output "packed $out"
}
