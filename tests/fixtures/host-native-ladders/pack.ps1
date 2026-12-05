# Synthetic geometry and base-game texture references; no game or mod assets copied.
param(
    [Parameter(Mandatory)] [string]$Library,
    [Parameter(Mandatory)] [string]$OutDir,
    [switch]$QuarkRelease
)
$ErrorActionPreference = 'Stop'
$Library = (Resolve-Path -LiteralPath $Library).Path
New-Item -ItemType Directory -Force $OutDir | Out-Null
$out = Join-Path (Resolve-Path -LiteralPath $OutDir).Path 'zz_ladder_fixture.mmc'
$temp = "$out.$([Guid]::NewGuid()).tmp"
Add-Type -AssemblyName System.IO.Compression, System.IO.Compression.FileSystem
function Write-Entry($zip, [string]$name, [string]$value) {
    $stream = $zip.CreateEntry($name).Open()
    try {
        $bytes = [Text.Encoding]::UTF8.GetBytes($value)
        $stream.Write($bytes, 0, $bytes.Length)
    } finally { $stream.Dispose() }
}
function Element($x1, $y1, $x2, $y2) {
    $faces = @{}
    foreach ($direction in 'north','south','west','east','up','down') {
        $faces[$direction] = @{ texture = '#rail' }
    }
    @{ from = @($x1,$y1,13); to = @($x2,$y2,16); faces = $faces }
}
$colors = @('white','orange','magenta','light_blue','yellow','lime','pink','gray','cyan','purple','red')
$zip = [IO.Compression.ZipFile]::Open($temp, 'Create')
try {
    Write-Entry $zip 'mod.json' '{"id":"zz_ladder_fixture","version":"0.1.0","abi":1}'
    $arch = @{ AMD64 = 'x86_64'; ARM64 = 'aarch64' }[$env:PROCESSOR_ARCHITECTURE]
    [IO.Compression.ZipFileExtensions]::CreateEntryFromFile($zip, $Library, "windows-$arch.dll") | Out-Null
    if ($QuarkRelease) {
        # Models and textures are resolved from the exact local release jar.
        $climbable = @('acacia','bamboo','birch','cherry','crimson','dark_oak','iron','jungle','mangrove','spruce','warped' | ForEach-Object { "quark:${_}_ladder" })
    } else {
        $elements = @((Element 1 0 3 16), (Element 13 0 15 16), (Element 3 2 13 4), (Element 3 7 13 9), (Element 3 12 13 14))
        $climbable = @()
        for ($i = 0; $i -lt $colors.Count; $i++) {
            $path = 'ladder_{0:00}' -f $i
            $climbable += "zz_ladder_fixture:$path"
            $texture = "minecraft:block/$($colors[$i])_wool"
            $model = @{ textures = @{ rail = $texture; particle = $texture }; elements = $elements } | ConvertTo-Json -Depth 12 -Compress
            Write-Entry $zip "assets/zz_ladder_fixture/models/block/$path.json" $model
        }
    }
    Write-Entry $zip 'data/minecraft/tags/block/climbable.json' (@{ values = $climbable } | ConvertTo-Json -Compress)
} finally { $zip.Dispose() }
Move-Item -LiteralPath $temp -Destination $out -Force
Write-Host $out
