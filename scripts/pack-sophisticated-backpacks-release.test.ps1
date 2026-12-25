# Exercise the real Backpacks packer with synthetic staged bytes and a stub Cargo.
$ErrorActionPreference = 'Stop'
$repoRoot = Split-Path $PSScriptRoot -Parent
$target = (New-Item -ItemType Directory -Force (Join-Path $repoRoot 'target')).FullName
$scratch = Join-Path $target "pack-backpacks-test-$([Guid]::NewGuid())"
$root = Join-Path $scratch 'fixture-repo'
$previousPath = $env:PATH
$LASTEXITCODE = 0

function cargo {
    switch ($args[0]) {
        'build' { }
        'pkgid' { 'path+file:///fixture#0.1.0' }
        'metadata' { @{ target_directory = $scratch } | ConvertTo-Json -Compress }
        default { throw "Unexpected Cargo invocation: $args" }
    }
}

# The actual Backpacks wrapper and packer run; only Cargo and the staged
# input writer are synthetic. Python unit tests separately exercise the
# real stage's pinned digest and preview conversion. Root's Rust unit test
# separately validates the actual checked-in assets in a full checkout.
$previewPrefix = 'assets/sophisticatedbackpacks'
$previewDescriptor = "$previewPrefix/moddedmc/item_definitions/sleeping_bag_preview.json"
$stockPreviewModel = "$previewPrefix/models/item/sleeping_bag_stock_preview.json"
$optionalPreviewModel = "$previewPrefix/models/item/sleeping_bag_preview.json"
$optionalPreviewTexture = "$previewPrefix/textures/block/sleeping_bag.png"
$optionalDescriptorBytes = '{"model":{"type":"minecraft:model","model":"sophisticatedbackpacks:item/sleeping_bag_preview","tints":[{"type":"minecraft:custom_model_data","index":0,"default":-9468520}]}}'

function python {
    if ($args.Count -notin @(4, 6) -or $args[0] -cne '-B' -or
        (Split-Path -Leaf $args[1]) -cne 'stage-sophisticated-backpacks-assets.py' -or
        $args[2] -cnotin @('fixture-base', 'fixture-base-collision')) {
        throw "Unexpected synthetic stage invocation: $args"
    }
    $optional = $args.Count -eq 6
    if ($optional -and ($args[4] -cne '--sleeping-preview-jar' -or
        $args[5] -cnotin @('fixture-preview', 'fixture-missing-descriptor', 'fixture-other-collision', 'fixture-double-descriptor'))) {
        throw "Unexpected synthetic preview invocation: $args"
    }
    $files = @{
        "$previewPrefix/fixture-probe.txt" = 'synthetic base asset'
    }
    if (($optional -and $args[5] -cne 'fixture-missing-descriptor') -or $args[2] -ceq 'fixture-base-collision') {
        $files[$previewDescriptor] = $optionalDescriptorBytes
    }
    if ($optional) {
        $files[$optionalPreviewModel] = 'synthetic optional geometry'
        $files[$optionalPreviewTexture] = 'synthetic optional texture'
    }
    if ($optional -and $args[5] -ceq 'fixture-other-collision') {
        $files[$stockPreviewModel] = 'unapproved geometry replacement'
    }
    $assetZip = [IO.Compression.ZipFile]::Open($args[3], [IO.Compression.ZipArchiveMode]::Create)
    try {
        foreach ($name in $files.Keys) {
            $writer = [IO.StreamWriter]::new($assetZip.CreateEntry($name).Open(), [System.Text.UTF8Encoding]::new($false))
            try { $writer.Write($files[$name]) } finally { $writer.Dispose() }
        }
        if ($optional -and $args[5] -ceq 'fixture-double-descriptor') {
            [void]$assetZip.CreateEntry($previewDescriptor)
        }
    } finally { $assetZip.Dispose() }
}

function Read-FixtureEntry($archive, [string] $name) {
    $entry = $archive.GetEntry($name)
    if (!$entry) { throw "Missing preview fixture entry: $name" }
    $reader = $entry.Open()
    $buffer = [IO.MemoryStream]::new()
    try {
        $reader.CopyTo($buffer)
        [Convert]::ToHexString($buffer.ToArray())
    } finally {
        $buffer.Dispose()
        $reader.Dispose()
    }
}

function Preview-Hex([string] $value) {
    [Convert]::ToHexString([Text.Encoding]::UTF8.GetBytes($value))
}

function Assert-PreviewArchive([string] $out, [bool] $optional) {
    $result = [IO.Compression.ZipFile]::OpenRead((Join-Path $out 'sophisticated-backpacks.mmc'))
    try {
        if (@($result.Entries | Where-Object { $_.FullName -ceq $previewDescriptor }).Count -ne 1) {
            throw 'Expected exactly one canonical sleeping preview descriptor'
        }
        $actual = Read-FixtureEntry $result $previewDescriptor
        $fallbackFile = Join-Path $root "mods/sophisticated-backpacks/resources/$previewDescriptor"
        $expected = if ($optional) {
            Preview-Hex $optionalDescriptorBytes
        } else {
            [Convert]::ToHexString([IO.File]::ReadAllBytes($fallbackFile))
        }
        if ($actual -cne $expected) { throw 'Unexpected sleeping preview descriptor bytes' }
        $modelFile = Join-Path $root "mods/sophisticated-backpacks/resources/$stockPreviewModel"
        if ((Read-FixtureEntry $result $stockPreviewModel) -cne [Convert]::ToHexString([IO.File]::ReadAllBytes($modelFile))) {
            throw 'Authored stock geometry missing or changed'
        }
        if ($optional) {
            if ((Read-FixtureEntry $result $optionalPreviewModel) -cne (Preview-Hex 'synthetic optional geometry') -or
                (Read-FixtureEntry $result $optionalPreviewTexture) -cne (Preview-Hex 'synthetic optional texture')) {
                throw 'Optional geometry or texture bytes changed'
            }
        } elseif ($result.GetEntry($optionalPreviewModel) -or $result.GetEntry($optionalPreviewTexture)) {
            throw 'A stock bundle picked up optional preview assets'
        }
    } finally { $result.Dispose() }
}

function Assert-PreviewRefusal([string] $case, [string] $base, [string] $optional, [string] $message) {
    $out = Join-Path $scratch $case
    $parameters = @{ ReleaseJar = $base; OutDir = $out }
    if ($optional) { $parameters.SleepingPreviewJar = $optional }
    try {
        & $backpackPacker @parameters
        throw 'Backpack packer accepted an invalid preview asset combination'
    } catch {
        if ($_.Exception.Message -cne $message) { throw }
    }
    if (Test-Path -LiteralPath (Join-Path $out 'sophisticated-backpacks.mmc')) {
        throw 'A failed preview pack wrote an output archive'
    }
}

try {
    # Scripts uses a sparse checkout. Exercise exact checked-in packer logic
    # against a tiny synthetic repo without requiring real mod resources.
    $scripts = (New-Item -ItemType Directory (Join-Path $root 'scripts') -Force).FullName
    foreach ($name in 'pack-mod.ps1', 'pack-sophisticated-backpacks-release.ps1', 'mod-dependencies.json') {
        Copy-Item -LiteralPath (Join-Path $PSScriptRoot $name) -Destination $scripts
    }
    $api = (New-Item -ItemType Directory (Join-Path $root 'api/src') -Force).FullName
    Copy-Item -LiteralPath (Join-Path $repoRoot 'api/src/abi.rs') -Destination $api
    New-Item -ItemType Directory (Join-Path $root 'target') -Force | Out-Null
    $resource = Join-Path $root 'mods/sophisticated-backpacks/resources'
    $localFiles = @{
        $previewDescriptor = '{"model":{"type":"minecraft:model","model":"sophisticatedbackpacks:item/sleeping_bag_stock_preview","tints":[{"type":"minecraft:custom_model_data","index":0,"default":-9468520}]}}'
        $stockPreviewModel = 'synthetic stock geometry'
    }
    foreach ($name in $localFiles.Keys) {
        $path = Join-Path $resource $name
        New-Item -ItemType Directory (Split-Path $path -Parent) -Force | Out-Null
        [IO.File]::WriteAllText($path, $localFiles[$name])
    }
    $profile = New-Item -ItemType Directory (Join-Path $scratch 'pack') -Force
    $prefix, $ext = if ($IsLinux) { 'lib', 'so' } elseif ($IsMacOS) { 'lib', 'dylib' } else { '', 'dll' }
    Set-Content (Join-Path $profile.FullName "${prefix}sophisticated_backpacks.$ext") 'fixture'
    $packer = Join-Path $scripts 'pack-mod.ps1'
    $backpackPacker = Join-Path $scripts 'pack-sophisticated-backpacks-release.ps1'
    $stockOut = Join-Path $scratch 'backpack-stock'
    & $packer -Crate 'sophisticated-backpacks' -OutDir $stockOut
    Assert-PreviewArchive $stockOut $false

    $baseOut = Join-Path $scratch 'backpack-base-assets'
    & $backpackPacker -ReleaseJar 'fixture-base' -OutDir $baseOut
    Assert-PreviewArchive $baseOut $false

    $previewOut = Join-Path $scratch 'backpack-optional-preview'
    & $backpackPacker -ReleaseJar 'fixture-base' -SleepingPreviewJar 'fixture-preview' -OutDir $previewOut
    Assert-PreviewArchive $previewOut $true

    Assert-PreviewRefusal 'backpack-unselected-preview' 'fixture-base-collision' '' "Duplicate resource path: $previewDescriptor"
    Assert-PreviewRefusal 'backpack-missing-preview' 'fixture-base' 'fixture-missing-descriptor' 'Missing requested asset definition override in AssetPack'
    Assert-PreviewRefusal 'backpack-duplicate-override' 'fixture-base' 'fixture-double-descriptor' "Duplicate resource path: $previewDescriptor"
    Assert-PreviewRefusal 'backpack-unrelated-collision' 'fixture-base' 'fixture-other-collision' "Duplicate resource path: $stockPreviewModel"
    Write-Host 'Backpack stock and optional preview packaging checks passed.'
} finally {
    $env:PATH = $previousPath
    if (Test-Path -LiteralPath $scratch) {
        $resolvedScratch = (Resolve-Path -LiteralPath $scratch).Path
        if ((Split-Path $resolvedScratch -Parent) -ne $target) { throw "Unexpected scratch path: $resolvedScratch" }
        Remove-Item -LiteralPath $resolvedScratch -Recurse -Force
    }
}
