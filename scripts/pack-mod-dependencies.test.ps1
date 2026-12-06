# Inspect archives from the same packer used by hosted previews. Stub only Cargo.
$ErrorActionPreference = 'Stop'
$root = Split-Path $PSScriptRoot -Parent
$target = (New-Item -ItemType Directory -Force (Join-Path $root 'target')).FullName
$scratch = Join-Path $target "pack-mod-test-$([Guid]::NewGuid())"
$previousPath = $env:PATH
$previousArch = $env:PROCESSOR_ARCHITECTURE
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
    Set-Content (Join-Path $profile.FullName 'create_new_age.dll') 'fixture'
    Set-Content (Join-Path $profile.FullName 'counter.dll') 'fixture'
    $env:PROCESSOR_ARCHITECTURE = 'AMD64'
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
    Write-Host 'Pack-Mod dependency checks passed.'
} finally {
    $env:PATH = $previousPath
    $env:PROCESSOR_ARCHITECTURE = $previousArch
    if (Test-Path -LiteralPath $scratch) {
        $resolvedScratch = (Resolve-Path -LiteralPath $scratch).Path
        if ((Split-Path $resolvedScratch -Parent) -ne $target) { throw "Unexpected scratch path: $resolvedScratch" }
        Remove-Item -LiteralPath $resolvedScratch -Recurse -Force
    }
}
