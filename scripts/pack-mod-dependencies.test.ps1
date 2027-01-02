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

function Get-UniqueZipEntryHash($archive, [string] $name) {
    $entries = @($archive.Entries | Where-Object { $_.FullName -ceq $name })
    if ($entries.Count -ne 1) { throw "Expected one physical ZIP member '$name', got $($entries.Count)" }
    $stream = $entries[0].Open()
    $sha = [Security.Cryptography.SHA256]::Create()
    try { return [Convert]::ToHexString($sha.ComputeHash($stream)) }
    finally { $sha.Dispose(); $stream.Dispose() }
}

function Assert-LegendaryProvenance {
    # No release JAR, art or audio is needed: exercise the actual Python stager
    # with synthetic fixtures, then the ordinary real pack-mod.ps1 archive path.
    $assets = Join-Path $scratch 'legendary-provenance.zip'
    $python = if (Get-Command python3 -ErrorAction SilentlyContinue) { 'python3' } else { 'python' }
    & $python -B (Join-Path $PSScriptRoot 'test_port_legendary_asset_staging.py') --packer-fixture $assets
    if ($LASTEXITCODE) { throw "Legendary synthetic asset staging failed ($LASTEXITCODE)" }
    $out = Join-Path $scratch 'legendary-provenance'
    & $packer -Crate 'legendary-monsters' -AssetPack $assets -OutDir $out
    $source = [IO.Compression.ZipFile]::OpenRead($assets)
    try {
        $package = [IO.Compression.ZipFile]::OpenRead((Join-Path $out 'legendary-monsters.mmc'))
        try {
            $notice = 'assets/legendary_monsters/moddedmc/notices/legendary-monsters-2.2.4.txt'
            $stagedHash = Get-UniqueZipEntryHash $source $notice
            if ((Get-UniqueZipEntryHash $package $notice) -cne $stagedHash) {
                throw 'Legendary source provenance bytes changed during normal pack-mod staging'
            }
            $licensePath = Join-Path $root 'mods/legendary-monsters/LICENSE.md'
            if ((Get-UniqueZipEntryHash $package 'LICENSE.md') -cne (Get-FileHash -LiteralPath $licensePath -Algorithm SHA256).Hash) {
                throw 'Legendary native source license was not preserved independently'
            }
        } finally { $package.Dispose() }
    } finally { $source.Dispose() }
    Write-Host 'Legendary synthetic staged source receipt and independent root license survived real pack-mod byte for byte.'
}

try {
    $profile = New-Item -ItemType Directory (Join-Path $scratch 'pack') -Force
    $prefix, $ext = if ($IsLinux) { 'lib', 'so' } elseif ($IsMacOS) { 'lib', 'dylib' } else { '', 'dll' }
    foreach ($name in 'create_new_age', 'counter', 'legendary_monsters') { Set-Content (Join-Path $profile.FullName "$prefix$name.$ext") 'fixture' }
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
    Assert-LegendaryProvenance
    Write-Host 'Pack-Mod dependency and asset provenance checks passed.'
} finally {
    $env:PATH = $previousPath
    if (Test-Path -LiteralPath $scratch) {
        $resolvedScratch = (Resolve-Path -LiteralPath $scratch).Path
        if ((Split-Path $resolvedScratch -Parent) -ne $target) { throw "Unexpected scratch path: $resolvedScratch" }
        Remove-Item -LiteralPath $resolvedScratch -Recurse -Force
    }
}
