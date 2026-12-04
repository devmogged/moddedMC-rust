# Pack a freshly built test DLL into independent Windows x64 fixtures.
param([Parameter(Mandatory)] [string] $Library)
$ErrorActionPreference = 'Stop'
$libraryPath = (Resolve-Path -LiteralPath $Library).Path
$root = [IO.Path]::GetFullPath((Join-Path $PSScriptRoot '..\..\..\..'))
$abi = [regex]::Match((Get-Content (Join-Path $root 'api\src\abi.rs') -Raw), 'ABI_VERSION: u32 = (\d+)').Groups[1].Value
if (!$abi) { throw 'Could not determine ABI' }
if ($env:PROCESSOR_ARCHITECTURE -ne 'AMD64') { throw 'Fixture requires Windows x64' }

$cache = Join-Path $root 'cache'
$parent = Join-Path $cache 'client-fixtures'
foreach ($dir in @($cache, $parent)) {
    if (!(Test-Path -LiteralPath $dir)) { New-Item -ItemType Directory -Path $dir | Out-Null }
    $entry = Get-Item -LiteralPath $dir
    if (!$entry.PSIsContainer -or ($entry.Attributes -band [IO.FileAttributes]::ReparsePoint)) {
        throw "Unsafe fixture cache directory: $dir"
    }
}
$output = Join-Path $parent "model-probe-$([Guid]::NewGuid().ToString('N'))"
New-Item -ItemType Directory -Path $output | Out-Null
Add-Type -AssemblyName System.IO.Compression, System.IO.Compression.FileSystem
$manifest = @{ id = 'client_model_probe'; version = '0.1.0'; abi = [int]$abi } | ConvertTo-Json -Compress
$model = '{"parent":"minecraft:block/cube_all","textures":{"all":"minecraft:block/emerald_block"}}'
$item = '{"parent":"client_model_probe:block/probe"}'

function Write-Entry($zip, [string]$name, [string]$value) {
    $stream = $zip.CreateEntry($name).Open()
    try {
        $bytes = [Text.Encoding]::UTF8.GetBytes($value)
        $stream.Write($bytes, 0, $bytes.Length)
    } finally { $stream.Dispose() }
}

foreach ($variant in 'good', 'broken', 'missing-parent', 'mesh') {
    $folder = Join-Path $output $variant
    New-Item -ItemType Directory -Path $folder | Out-Null
    $zip = [IO.Compression.ZipFile]::Open((Join-Path $folder 'client_model_probe.mmc'), 'Create')
    try {
        Write-Entry $zip 'mod.json' $manifest
        [IO.Compression.ZipFileExtensions]::CreateEntryFromFile($zip, $libraryPath, 'windows-x86_64.dll') | Out-Null
        Write-Entry $zip 'assets/client_model_probe/models/item/probe.json' $item
        # A valid JSON model with an unresolved parent exercises ModelDiscovery's
        # Missing block model warning, rather than an earlier parse failure.
        # The host preserves base-game references instead of substituting its
        # own missing custom-asset placeholder.
        $block = switch ($variant) {
            'good' { $model }
            'mesh' { $model }
            'broken' { '{' }
            'missing-parent' { '{"parent":"minecraft:block/moddedmc_testkit_absent_parent"}' }
        }
        Write-Entry $zip 'assets/client_model_probe/models/block/probe.json' $block
        if ($variant -in 'good', 'mesh') {
            Write-Entry $zip 'assets/client_model_probe/moddedmc/display_parts.json' '{"probe":"client_model_probe:item/probe"}'
        }
        if ($variant -eq 'mesh') {
            # Two opposite-facing quads using a vanilla texture. The good variant
            # retains the same carrier and item model but has no custom mesh.
            $mesh = '{"version":1,"layers":[{"texture":"minecraft:textures/block/emerald_block.png","full_bright":true,"uv_scroll":[0.125,0.0625],"quads":[[[-0.5,-0.5,0,0,1],[0.5,-0.5,0,1,1],[0.5,0.5,0,1,0],[-0.5,0.5,0,0,0]],[[-0.5,0.5,0,0,0],[0.5,0.5,0,1,0],[0.5,-0.5,0,1,1],[-0.5,-0.5,0,0,1]]]}]}'
            Write-Entry $zip 'assets/client_model_probe/moddedmc/meshes/moddedmc/parts/probe.json' $mesh
        }
    } finally { $zip.Dispose() }
}
Write-Output $output
