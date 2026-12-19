# Inspect archives from the same packer used by hosted previews. Stub only Cargo.
$ErrorActionPreference = 'Stop'
$root = Split-Path $PSScriptRoot -Parent
$target = (New-Item -ItemType Directory -Force (Join-Path $root 'target')).FullName
$scratch = Join-Path $target "pack-mod-test-$([Guid]::NewGuid())"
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

function Assert-Dependencies($case, $crate, [string[]] $expected, [hashtable] $packOptions = @{}) {
    $out = Join-Path $scratch $case
    & $packer -Crate $crate -OutDir $out @packOptions
    $zip = [IO.Compression.ZipFile]::OpenRead((Join-Path $out "$crate.mmc"))
    try {
        $entry = $zip.GetEntry('mod.json')
        if (!$entry) { throw "$case did not emit mod.json" }
        $reader = [IO.StreamReader]::new($entry.Open())
        try { $manifest = $reader.ReadToEnd() | ConvertFrom-Json } finally { $reader.Dispose() }
    } finally { $zip.Dispose() }
    if ($manifest.id -cne $crate) { throw "$case emitted mod ID '$($manifest.id)', expected '$crate'" }
    if ($expected.Count -eq 0) {
        if ($manifest.PSObject.Properties['dependencies']) { throw "$case emitted unexpected dependencies" }
    } elseif ($manifest.dependencies -isnot [array] -or
        $manifest.dependencies.Count -ne $expected.Count -or
        ($manifest.dependencies -join ',') -cne ($expected -join ',')) {
        throw "$case expected dependencies [$($expected -join ',')], got [$($manifest.dependencies -join ',')]"
    }
    Write-Host "$case verified $crate.mmc mod.json dependencies [$($expected -join ',')]"
}

try {
    $profile = New-Item -ItemType Directory (Join-Path $scratch 'pack') -Force
    $prefix, $ext = if ($IsLinux) { 'lib', 'so' } elseif ($IsMacOS) { 'lib', 'dylib' } else { '', 'dll' }
    foreach ($name in 'create_new_age', 'counter') { Set-Content (Join-Path $profile.FullName "$prefix$name.$ext") 'fixture' }
    $packer = Join-Path $PSScriptRoot 'pack-mod.ps1'

    Assert-Dependencies 'declared-default' 'create-new-age' @('create')
    Assert-Dependencies 'independent-default' 'counter' @()
    Assert-Dependencies 'explicit-replacement' 'create-new-age' @('other', 'second') @{ Dependencies = @('other, second') }
    Assert-Dependencies 'explicit-empty' 'create-new-age' @() @{ Dependencies = @() }
    Assert-Dependencies 'independent-explicit' 'counter' @('other') @{ Dependencies = @('other') }
    try {
        & $packer -Crate 'create-new-age' -OutDir (Join-Path $scratch 'duplicate') -Dependencies 'create,create'
        throw 'Packer accepted duplicate dependencies'
    } catch {
        if ($_.Exception.Message -ne 'Invalid, self or duplicate dependency: create') { throw }
    }
    $key = 'assets/saintsdragons/textures/gui/dragon_inventory_gui.png'
    Set-Content -LiteralPath (Join-Path $profile.FullName "${prefix}saints_dragons.$ext") 'fixture'
    $fixtureOverlay = Join-Path $scratch 'synthetic-gui-override.zip'
    $overlayZip = [IO.Compression.ZipFile]::Open($fixtureOverlay, 'Create')
    try {
        $writer = $overlayZip.CreateEntry($key).Open()
        try { $writer.WriteByte(7) } finally { $writer.Dispose() }
    } finally { $overlayZip.Dispose() }
    $defaultTexture = [IO.File]::ReadAllBytes((Join-Path $root "mods/saints-dragons/resources/$key"))
    foreach ($overlay in @($false, $true)) {
        $options = if ($overlay) { @{ AssetPack = $fixtureOverlay; ReplaceGuiTextures = @($key) } } else { @{} }
        $out = Join-Path $scratch "saints-gui-$overlay"
        & $packer -Crate 'saints-dragons' -OutDir $out @options
        $zip = [IO.Compression.ZipFile]::OpenRead((Join-Path $out 'saints-dragons.mmc'))
        try {
            $entry = @($zip.Entries | Where-Object FullName -ceq $key)
            if ($entry.Count -ne 1) { throw 'Missing or duplicate GUI texture' }
            $stream = $entry[0].Open()
            try { $actual = [Convert]::ToHexString([Security.Cryptography.SHA256]::HashData($stream)) }
            finally { $stream.Dispose() }
            $expected = if ($overlay) { [byte[]]@(7) } else { $defaultTexture }
            if ($actual -ne [Convert]::ToHexString([Security.Cryptography.SHA256]::HashData([byte[]]$expected))) {
                throw "Incorrect GUI texture precedence for overlay=$overlay"
            }
        } finally { $zip.Dispose() }
    }
    foreach ($case in @(
        @{ options = @{ AssetPack = $fixtureOverlay }; message = 'Duplicate resource path:' },
        @{ options = @{ ReplaceGuiTextures = @($key) }; message = 'Invalid or duplicate GUI texture override:' },
        @{ options = @{ AssetPack = $fixtureOverlay; ReplaceGuiTextures = @($key, $key) }; message = 'Invalid or duplicate GUI texture override:' },
        @{ options = @{ AssetPack = $fixtureOverlay; ReplaceGuiTextures = @($key, 'assets/saintsdragons/textures/gui/other.png') }; message = 'Missing requested asset definition override' },
        @{ options = @{ AssetPack = $fixtureOverlay; ReplaceGuiTextures = @('assets/saintsdragons/textures/gui/other.json') }; message = 'Invalid or duplicate GUI texture override:' }
    )) {
        $options = $case.options
        try {
            & $packer -Crate 'saints-dragons' -OutDir (Join-Path $scratch 'rejected-gui') @options
            throw 'Packer accepted an invalid GUI texture override'
        } catch {
            if (!$_.Exception.Message.StartsWith($case.message)) { throw }
        }
    }
    Write-Host 'Pack-Mod dependency and GUI override checks passed.'
} finally {
    $env:PATH = $previousPath
    if (Test-Path -LiteralPath $scratch) {
        $resolvedScratch = (Resolve-Path -LiteralPath $scratch).Path
        if ((Split-Path $resolvedScratch -Parent) -ne $target) { throw "Unexpected scratch path: $resolvedScratch" }
        Remove-Item -LiteralPath $resolvedScratch -Recurse -Force
    }
}
