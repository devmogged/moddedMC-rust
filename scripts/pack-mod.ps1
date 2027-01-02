# Builds a Rust mod and packs it as <OutDir>\<crate>.mmc, the file server owners drop into mods/.
#   scripts\pack-mod.ps1 -Crate wayshrine [-Release] [-OutDir target\mods] [-Dependencies create,other] [-AssetPack path.zip]
# A .mmc is a zip: mod.json (id, version, abi, optional dependencies) plus one library per platform, named
# <os>-<arch>.<ext> (windows-x86_64.dll, linux-x86_64.so, macos-aarch64.dylib), plus the crate's
# resources\data\ and resources\assets\ as data\ and assets\. This script adds the library for the machine it runs on; add other
# platforms' builds to the zip the same way.
# Runtime dependencies default to mod-dependencies.json. -Dependencies replaces that package's list.
param(
    [Parameter(Mandatory)] [string] $Crate,
    [string] $OutDir,  # default: target\mods
    [string[]] $Dependencies = @(),
    [string] $AssetPack,
    [string] $BookJar,
    # Opt-in original server JSON, retained at the same resource location. Keys are exact paths, values are SHA-256.
    [string] $DataJar,
    [hashtable] $OriginalData = @{},
    [switch] $IncludeStructureTemplates,
    [switch] $IncludeRegistryMappings,
    [hashtable] $ServerAssetCopies = @{},
    [string[]] $Features = @(),
    [string[]] $ReplaceSoundDefinitions = @(),
    [string[]] $ReplaceItemDefinitions = @(),
    [string[]] $ReplaceGuiTextures = @(),
    # Fat-LTO build for distribution. The default pack profile skips LTO and stays incremental.
    [switch] $Release,
    # Build an isolated generated crate without enrolling it in mods/*.
    [string] $ManifestPath
)
$ErrorActionPreference = 'Stop'
$root = Split-Path $PSScriptRoot -Parent
$crateRoot = Join-Path $root "mods/$Crate"
$manifestArgs = @()
if ($ManifestPath) {
    $manifestFile = (Resolve-Path -LiteralPath $ManifestPath).Path
    $crateRoot = Split-Path $manifestFile -Parent
    $manifestArgs = @('--manifest-path', $manifestFile)
}
if (-not $OutDir) { $OutDir = Join-Path $root 'target/mods' }
$cargoBin = Join-Path $HOME '.cargo/bin'
$env:PATH = "$cargoBin$([IO.Path]::PathSeparator)$env:PATH"

Push-Location $root
try {
    $profile = if ($Release) { 'release' } else { 'pack' }
    $buildArgs = @('--profile', $profile, '-p', $Crate)
    if ($Features.Count) { $buildArgs += @('--features', ($Features -join ',')) }
    if ($ManifestPath) {
        # Cargo fingerprints local crates relative to their workspace. With a shared target
        # two different trials can look like the same crate, even with different src/lib.rs.
        # Distinguish just this library and keep its SDK dependencies reusable.
        cargo rustc @buildArgs @manifestArgs --lib -- "-Cmetadata=$manifestFile"
    } else {
        cargo build @buildArgs
    }
    if ($LASTEXITCODE) { throw "cargo failed ($LASTEXITCODE)" }
    $version = ((cargo pkgid -p $Crate @manifestArgs) -split '[@#]')[-1]
    if ($LASTEXITCODE -or !$version) { throw "cargo pkgid did not resolve $Crate" }
    $workspace = cargo metadata --format-version 1 --no-deps @manifestArgs | ConvertFrom-Json
    $targetDir = $workspace.target_directory
    if ($LASTEXITCODE -or !$targetDir) { throw "cargo metadata did not resolve the target directory" }
    if ($ManifestPath -and !($workspace.packages | Where-Object { $_.name -ceq $Crate -and $_.manifest_path -eq $manifestFile })) {
        throw "ManifestPath does not describe $Crate"
    }
} finally { Pop-Location }

$abi = [regex]::Match((Get-Content (Join-Path $root 'api/src/abi.rs') -Raw), 'ABI_VERSION: u32 = (\d+)').Groups[1].Value
$arch = @{ X64 = 'x86_64'; Arm64 = 'aarch64' }["$([Runtime.InteropServices.RuntimeInformation]::OSArchitecture)"]
# Same <os>-<arch>.<ext> name the host looks for (native.rs).
$os, $prefix, $ext = if ($IsLinux) { 'linux', 'lib', 'so' } elseif ($IsMacOS) { 'macos', 'lib', 'dylib' } else { 'windows', '', 'dll' }
$library = Join-Path $targetDir "$profile/$prefix$($Crate -replace '-', '_').$ext"

$metadata = @{ id = $Crate; version = $version; abi = [int]$abi }
if ($PSBoundParameters.ContainsKey('Dependencies')) {
    $Dependencies = foreach ($group in $Dependencies) {
        $group.Split(',') | ForEach-Object { $_.Trim() }
    }
} else {
    $declaredDependencies = Get-Content -Raw -LiteralPath (Join-Path $PSScriptRoot 'mod-dependencies.json') | ConvertFrom-Json
    $Dependencies = $declaredDependencies.PSObject.Properties[$Crate].Value
}
$deps = [Collections.Generic.List[string]]::new()
foreach ($dep in $Dependencies) {
    if ($dep -cnotmatch '^[a-z0-9_.-]+\z' -or $dep -eq $Crate -or $deps.Contains($dep)) {
        throw "Invalid, self or duplicate dependency: $dep"
    }
    $deps.Add($dep)
}
if ($deps.Count -gt 32) { throw 'Too many dependencies (maximum 32)' }
if ($deps.Count -gt 0) { $metadata.dependencies = [string[]]$deps.ToArray() }
$metadataJson = $metadata | ConvertTo-Json -Compress

Add-Type -AssemblyName System.IO.Compression, System.IO.Compression.FileSystem
New-Item -ItemType Directory -Force $OutDir | Out-Null
$out = Join-Path (Resolve-Path $OutDir) "$Crate.mmc"
$scratch = "$out.$([Guid]::NewGuid()).tmp"
$names = [Collections.Generic.HashSet[string]]::new([StringComparer]::Ordinal)
$localLanguages = [Collections.Generic.Dictionary[string,string]]::new([StringComparer]::Ordinal)
$assetOverrides = [Collections.Generic.HashSet[string]]::new([StringComparer]::Ordinal)
foreach ($name in $ReplaceSoundDefinitions) {
    if (!$AssetPack -or $name -cnotmatch '^assets/[a-z0-9_-]+/sounds\.json$' -or !$assetOverrides.Add($name)) {
        throw "Invalid or duplicate sound definition override: $name"
    }
}
foreach ($name in $ReplaceItemDefinitions) {
    if (!$AssetPack -or $name -cnotmatch '^assets/[a-z0-9_.-]+/moddedmc/item_definitions/[a-z0-9_.-]+\.json$' -or !$assetOverrides.Add($name)) {
        throw "Invalid or duplicate item definition override: $name"
    }
}
foreach ($name in $ReplaceGuiTextures) {
    if (!$AssetPack -or $name -cnotmatch '^assets/[a-z0-9_.-]+/textures/gui/[a-z0-9_-]+\.png$' -or !$assetOverrides.Add($name)) {
        throw "Invalid or duplicate GUI texture override: $name"
    }
}
$pendingOverrides = [Collections.Generic.HashSet[string]]::new([StringComparer]::Ordinal)
$replacedOverrides = 0
$zip = [IO.Compression.ZipFile]::Open($scratch, 'Create')
try {
    $manifest = $zip.CreateEntry('mod.json').Open()
    $bytes = [Text.Encoding]::UTF8.GetBytes($metadataJson)
    $manifest.Write($bytes, 0, $bytes.Length)
    $manifest.Dispose()
    [IO.Compression.ZipFileExtensions]::CreateEntryFromFile($zip, $library, "$os-$arch.$ext") | Out-Null
    # Keep local guide text out of the Rust sources. Full release asset packs
    # already carry it. A server-only package can read just the book from a JAR.
    if ($BookJar -or ($AssetPack -and (Test-Path -LiteralPath (Join-Path $crateRoot 'book-rules.json')))) {
        $bookArgs = @($BookJar)
        if (!$BookJar) { $bookArgs = @($AssetPack, '--optional') }
        $book = python -B (Join-Path $PSScriptRoot 'port_books.py') @bookArgs --port $crateRoot --pack
        if ($LASTEXITCODE) { throw "Book staging failed for $Crate" }
        foreach ($page in ($book | ConvertFrom-Json).PSObject.Properties) {
            $name = $page.Name
            if (!$names.Add($name)) { throw "Duplicate resource path: $name" }
            $writer = $zip.CreateEntry($name).Open()
            try {
                $bytes = [Convert]::FromBase64String($page.Value)
                $writer.Write($bytes, 0, $bytes.Length)
            } finally { $writer.Dispose() }
        }
    }
    # resources\data\ loads like a datapack; resources\assets\ goes into the players' resource pack.
    foreach ($folder in 'data', 'assets') {
        $dir = Join-Path $crateRoot "resources/$folder"
        if (-not (Test-Path -LiteralPath $dir)) { continue }
        Get-ChildItem -LiteralPath $dir -Recurse -File | ForEach-Object {
            $name = "$folder/" + $_.FullName.Substring($dir.Length + 1).Replace('\', '/')
            # Language overlays add port-specific translations to the original asset pack.
            # Defer them until we know whether the pack provides the same locale.
            if ($AssetPack -and $name -cmatch '^assets/[a-z0-9_.-]+/lang/[a-z0-9_]+\.json$') {
                $localLanguages.Add($name, $_.FullName)
                return
            }
            if ($assetOverrides.Contains($name)) {
                [void]$pendingOverrides.Add($name)
                return
            }
            [void]$names.Add($name)
            [IO.Compression.ZipFileExtensions]::CreateEntryFromFile($zip, $_.FullName, $name) | Out-Null
        }
    }
    if ($AssetPack) {
        $assets = [IO.Compression.ZipFile]::OpenRead((Resolve-Path -LiteralPath $AssetPack).Path)
        try {
            foreach ($entry in $assets.Entries) {
                $name = $entry.FullName
                $isAsset = $name.StartsWith('assets/', [StringComparison]::Ordinal)
                $isTemplate = $IncludeStructureTemplates -and $name -cmatch '^data/[a-z0-9_.-]+/structure/([a-z0-9_.-]+/)*[a-z0-9_.-]+\.nbt$'
                $isMapping = $IncludeRegistryMappings -and $name -cmatch '^data/[a-z0-9_.-]+/registry/([a-z0-9_.-]+/)*[a-z0-9_.-]+\.json$'
                if ((!$isAsset -and !$isTemplate -and !$isMapping) -or !$entry.Name) { continue }
                if (($isAsset -and $name -cnotmatch '^assets/[a-z0-9_.-]+(/[a-z0-9_.-]+)+$') -or
                    ($name -split '/') -contains '..' -or ($name -split '/') -contains '.') {
                    throw "Invalid resource path in AssetPack: $name"
                }
                if (!$names.Add($name)) { throw "Duplicate resource path: $name" }
                if ($entry.Length -gt 8MB) { throw "Resource exceeds the host's asset limit: $name" }
                if ($assetOverrides.Contains($name)) {
                    if (!$pendingOverrides.Remove($name)) { throw "No local asset definition to replace: $name" }
                    $replacedOverrides++
                }
                $reader = $entry.Open()
                try {
                    $writer = $zip.CreateEntry($name).Open()
                    try {
                        if ($localLanguages.ContainsKey($name)) {
                            $text = [IO.StreamReader]::new($reader)
                            try { $translations = $text.ReadToEnd() | ConvertFrom-Json } finally { $text.Dispose() }
                            $overlay = [IO.File]::ReadAllText($localLanguages[$name]) | ConvertFrom-Json
                            foreach ($property in $overlay.PSObject.Properties) {
                                $translations | Add-Member -NotePropertyName $property.Name -NotePropertyValue $property.Value -Force
                            }
                            $bytes = [Text.Encoding]::UTF8.GetBytes(($translations | ConvertTo-Json -Depth 4 -Compress))
                            if ($bytes.Length -gt 8MB) { throw "Merged language resource exceeds the host's asset limit: $name" }
                            $writer.Write($bytes, 0, $bytes.Length)
                            [void]$localLanguages.Remove($name)
                        } else {
                            $reader.CopyTo($writer)
                        }
                    } finally { $writer.Dispose() }
                } finally { $reader.Dispose() }
            }
            # Large client resources can also be consumed by a mod on the server.
            # Split the copies at the SDK resource read limit; preserve exact bytes.
            foreach ($sourceName in $ServerAssetCopies.Keys) {
                $prefix = $ServerAssetCopies[$sourceName]
                if ($prefix -cnotmatch '^data/[a-z0-9_.-]+(/[a-z0-9_.-]+)+$' -or
                    ($prefix -split '/') -contains '..' -or ($prefix -split '/') -contains '.') {
                    throw "Invalid server asset destination: $prefix"
                }
                $entry = $assets.GetEntry($sourceName)
                if (!$entry -or $entry.Length -gt 16MB) { throw "Invalid server asset: $sourceName" }
                $reader = $entry.Open()
                try {
                    $buffer = [byte[]]::new(4MB)
                    $index = 0
                    do {
                        $count = 0
                        while ($count -lt $buffer.Length) {
                            $read = $reader.Read($buffer, $count, $buffer.Length - $count)
                            if (!$read) { break }
                            $count += $read
                        }
                        if (!$count) { break }
                        $name = "$prefix.$index.bin"
                        if (!$names.Add($name)) { throw "Duplicate resource path: $name" }
                        $writer = $zip.CreateEntry($name).Open()
                        try { $writer.Write($buffer, 0, $count) } finally { $writer.Dispose() }
                        $index++
                    } while ($count -eq $buffer.Length)
                } finally { $reader.Dispose() }
            }
        } finally { $assets.Dispose() }
    }
    if ($OriginalData.Count -or $DataJar) {
        if (!$DataJar -or !$OriginalData.Count -or $OriginalData.Count -gt 32) { throw 'DataJar needs 1–32 pinned original data files' }
        $source = [IO.Compression.ZipFile]::OpenRead((Resolve-Path -LiteralPath $DataJar).Path)
        try {
            foreach ($name in $OriginalData.Keys) {
                if ($name -cnotmatch '^data/[a-z0-9_.-]+(/[a-z0-9_.-]+)+\.json\z' -or
                    ($name -split '/') -contains '.' -or ($name -split '/') -contains '..' -or
                    $OriginalData[$name] -cnotmatch '^[0-9a-f]{64}\z' -or !$names.Add($name)) {
                    throw "Invalid or duplicate original data path: $name"
                }
                $matchesForPath = @($source.Entries | Where-Object { $_.FullName -ceq $name })
                if ($matchesForPath.Count -ne 1 -or $matchesForPath[0].Length -gt 512KB) { throw "Missing, ambiguous, or oversized original data: $name" }
                $reader = $matchesForPath[0].Open()
                try {
                    $hash = [Convert]::ToHexString([Security.Cryptography.SHA256]::HashData($reader)).ToLowerInvariant()
                    if ($hash -cne $OriginalData[$name]) { throw "Original data digest differs: $name" }
                } finally { $reader.Dispose() }
                $reader = $matchesForPath[0].Open()
                try {
                    $writer = $zip.CreateEntry($name).Open()
                    try { $reader.CopyTo($writer) } finally { $writer.Dispose() }
                } finally { $reader.Dispose() }
            }
        } finally { $source.Dispose() }
    }
    foreach ($name in $localLanguages.Keys) {
        if (!$names.Add($name)) { throw "Duplicate resource path: $name" }
        [IO.Compression.ZipFileExtensions]::CreateEntryFromFile($zip, $localLanguages[$name], $name) | Out-Null
    }
    if ($pendingOverrides.Count -or $replacedOverrides -ne $assetOverrides.Count) {
        throw 'Missing requested asset definition override in AssetPack'
    }
    $license = Join-Path $crateRoot 'LICENSE.md'
    if (Test-Path -LiteralPath $license) {
        [IO.Compression.ZipFileExtensions]::CreateEntryFromFile($zip, $license, 'LICENSE.md') | Out-Null
    }
    $zip.Dispose()
    if ([IO.File]::Exists($out)) {
        [IO.File]::Replace($scratch, $out, [NullString]::Value)
    } else {
        [IO.File]::Move($scratch, $out)
    }
} finally {
    $zip.Dispose()
    if ([IO.File]::Exists($scratch)) { [IO.File]::Delete($scratch) }
}
Write-Host "packed $out ($((Get-Item $out).Length) bytes)"
