# Prebuilt testkit/Companion binaries only. A checksum pins the selected bundle,
# not the trustworthiness of its Java code. Never extract input build scripts.
# PowerShell Desktop compatibility matters for the Windows harness.
Add-Type -AssemblyName System.IO.Compression
Add-Type -AssemblyName System.IO.Compression.FileSystem

# Git config --get-regexp exits 1 with no output when no name matches.
# Every other status or stdout/stderr output leaves input custody unverified.
function Assert-ClientBundleGitFilterClear([int]$Status, [object[]]$Output) {
    if ($Status -ne 1 -or $Output.Count -ne 0) {
        throw 'Bundle source has effective Git clean/process filters or the filter query failed.'
    }
}

function Get-ClientBundlePlainPath([string]$Path, [bool]$Directory, [switch]$ExclusiveArtifact) {
    if (-not $Path -or -not [IO.Path]::IsPathRooted($Path) -or
            ($env:OS -eq 'Windows_NT' -and $Path -notmatch '^[A-Za-z]:[\\/]')) {
        throw 'Client bundle paths must be explicit local absolute paths.'
    }
    $full = [IO.Path]::GetFullPath($Path)
    $cursor = $full
    $expectedDirectory = $Directory
    while ($cursor) {
        $item = Get-Item -LiteralPath $cursor -Force -ErrorAction Stop
        $link = [bool]($item.Attributes -band [IO.FileAttributes]::ReparsePoint)
        if ($item.PSIsContainer -ne $expectedDirectory -or $link) {
            # Name only the offending component, not the caller's full path.
            $name = $item.Name -replace '[^A-Za-z0-9._+ -]', '?'
            if ($name.Length -gt 80) { $name = $name.Substring(0, 80) }
            if ($link) { throw "Client bundle path component '$name' is linked; supply the physical local path." }
            $kind = if ($expectedDirectory) { 'directory' } else { 'file' }
            throw "Client bundle path component '$name' has an unexpected type; expected $kind."
        }
        # Only raw bundle/package artifacts require exclusive regular-file custody.
        # Core on Unix exposes non-following stat metadata on provider items.
        # Leave Windows/Desktop and trusted checkout/toolchain paths unchanged.
        if ($ExclusiveArtifact -and -not $expectedDirectory -and
                $PSVersionTable.PSEdition -ceq 'Core' -and -not $IsWindows) {
            $statProperty = $item.PSObject.Properties['UnixStat']
            if ($null -eq $statProperty -or $null -eq $statProperty.Value) {
                throw 'Client bundle Unix artifact metadata is unavailable.'
            }
            $stat = $statProperty.Value
            if ([string]$stat.ItemType -cne 'File' -or $stat.HardlinkCount -ne 1) {
                throw 'Client bundle Unix artifact must be a regular file with exactly one link.'
            }
        }
        $parent = Split-Path -Path $cursor -Parent
        if (-not $parent -or $parent -eq $cursor) { break }
        $cursor = $parent
        $expectedDirectory = $true
    }
    return $full
}

# All new children are inside an already validated, privately owned parent.
# Literal .NET creation avoids PowerShell provider wildcard interpretation.
function New-ClientBundleFreshDirectory([string]$Path) {
    $null = Get-ClientBundlePlainPath (Split-Path $Path -Parent) $true
    $existing = Get-Item -LiteralPath $Path -Force -ErrorAction SilentlyContinue
    if ($null -ne $existing -or [IO.File]::Exists($Path) -or [IO.Directory]::Exists($Path)) {
        throw 'Client bundle destination directory must be fresh.'
    }
    [void][IO.Directory]::CreateDirectory($Path)
    $directory = Get-ClientBundlePlainPath $Path $true
    if (@(Get-ChildItem -LiteralPath $directory -Force).Count -ne 0) {
        throw 'Client bundle destination directory is not empty.'
    }
    return $directory
}

function Get-ClientBundleStreamHash([IO.Stream]$Stream) {
    $algorithm = [Security.Cryptography.SHA256]::Create()
    try {
        $Stream.Position = 0
        $digest = [BitConverter]::ToString($algorithm.ComputeHash($Stream)).Replace('-', '').ToLowerInvariant()
        $Stream.Position = 0
        return $digest
    } finally { $algorithm.Dispose() }
}

function Assert-ClientBundleHex($Value, [int]$Length, [string]$Label) {
    if ($Value -isnot [string] -or $Value -cnotmatch ("^[0-9a-f]{" + $Length + "}$")) {
        throw "Invalid client bundle $Label."
    }
}

function Get-ClientBundleProjectProperty([string]$Project, [string]$Name) {
    $path = Join-Path $Project 'gradle.properties'
    $null = Get-ClientBundlePlainPath $path $false
    $prefix = "$Name="
    $lines = @(Get-Content -LiteralPath $path | Where-Object { $_.StartsWith($prefix, [StringComparison]::Ordinal) })
    if ($lines.Count -ne 1) { throw "Expected one client project property: $Name." }
    $value = $lines[0].Substring($prefix.Length)
    if ($value -cnotmatch '^[A-Za-z0-9][A-Za-z0-9._+-]{0,63}$') { throw "Invalid client project property: $Name." }
    return $value
}

# Keep the runtime identity an explicit allowlist, not an arbitrary version.
# The manifest schema is unchanged; source-matched legacy and current stock
# runtimes have distinct canonical IDs.
function Get-ClientBundleRuntimeId([string]$Minecraft) {
    if ($Minecraft -ceq '26.3') { return 'stock-26.3-v1' }
    if ($Minecraft -ceq '26.4.1') { return 'stock-26.4.1-v1' }
    throw 'Unsupported client bundle Minecraft version.'
}

function Get-ClientBundleRuntime([string]$Companion, [string]$Testkit) {
    $result = [ordered]@{}
    foreach ($pair in @(
        @('minecraft', 'minecraft_version'),
        @('loader', 'loader_version'),
        @('loom', 'loom_version'),
        @('fabric_api', 'fabric_api_version')
    )) {
        $value = Get-ClientBundleProjectProperty $Companion $pair[1]
        if ((Get-ClientBundleProjectProperty $Testkit $pair[1]) -cne $value) {
            throw "Client bundle projects disagree on $($pair[0])."
        }
        $result[$pair[0]] = $value
    }
    $null = Get-ClientBundleRuntimeId $result.minecraft
    return [pscustomobject]$result
}

# A canonical, small, flat manifest. Exact re-encoding rejects duplicate keys
# (which ConvertFrom-Json alone can collapse), extra keys, wrong key casing,
# ambiguous numbers or alternate encodings even on Windows PowerShell.
function ConvertTo-ClientBundleManifest($Value) {
    if ($Value.schema -ne 1 -or $Value.runtime -isnot [string]) {
        throw 'Unsupported client bundle manifest.'
    }
    foreach ($key in @('minecraft','loader','loom','fabric_api','companion_version','testkit_version')) {
        if ($Value.$key -isnot [string] -or $Value.$key -cnotmatch '^[A-Za-z0-9][A-Za-z0-9._+-]{0,63}$') {
            throw "Invalid client bundle $key."
        }
    }
    $runtimeId = Get-ClientBundleRuntimeId $Value.minecraft
    if ($Value.runtime -cne $runtimeId) { throw 'Client bundle runtime ID does not match Minecraft version.' }
    foreach ($key in @('companion_commit','testkit_commit')) {
        Assert-ClientBundleHex $Value.$key 40 $key
    }
    foreach ($key in @('companion_input_sha256','testkit_input_sha256','companion_sha256','testkit_sha256')) {
        Assert-ClientBundleHex $Value.$key 64 $key
    }
    foreach ($key in @('companion_bytes','testkit_bytes')) {
        if ($Value.$key -isnot [int] -and $Value.$key -isnot [long]) {
            throw "Invalid client bundle $key."
        }
        if ($Value.$key -le 0 -or $Value.$key -gt 64MB) { throw "Oversized or empty client bundle $key." }
    }
    return ([ordered]@{
        schema = 1
        runtime = $runtimeId
        minecraft = $Value.minecraft
        loader = $Value.loader
        loom = $Value.loom
        fabric_api = $Value.fabric_api
        companion_commit = $Value.companion_commit
        testkit_commit = $Value.testkit_commit
        companion_input_sha256 = $Value.companion_input_sha256
        testkit_input_sha256 = $Value.testkit_input_sha256
        companion_version = $Value.companion_version
        testkit_version = $Value.testkit_version
        companion_sha256 = $Value.companion_sha256
        testkit_sha256 = $Value.testkit_sha256
        companion_bytes = [long]$Value.companion_bytes
        testkit_bytes = [long]$Value.testkit_bytes
    } | ConvertTo-Json -Compress)
}

function Copy-ClientBundleBytes([IO.Stream]$SourceStream, [IO.Stream]$DestinationStream, [long]$ExactLength, [long]$Limit) {
    if ($ExactLength -le 0 -or $ExactLength -gt $Limit) { throw 'Invalid client bundle member size.' }
    $buffer = New-Object byte[] (64KB)
    $total = [long]0
    while (($read = $SourceStream.Read($buffer, 0, $buffer.Length)) -gt 0) {
        $total += $read
        if ($total -gt $Limit -or $total -gt $ExactLength) { throw 'Client bundle member exceeds its declared size.' }
        $DestinationStream.Write($buffer, 0, $read)
    }
    if ($total -ne $ExactLength) { throw 'Incomplete client bundle member.' }
}

function Get-ClientBundleEntryText($Entry, [long]$Limit) {
    $readerStream = $Entry.Open()
    $output = [IO.MemoryStream]::new()
    try {
        Copy-ClientBundleBytes $readerStream $output $Entry.Length $Limit
        return [Text.UTF8Encoding]::new($false, $true).GetString($output.ToArray())
    } finally { $readerStream.Dispose(); $output.Dispose() }
}

function Get-ClientBundleJarMetadata([string]$Path, [string]$Kind, $Manifest) {
    $expectedId = if ($Kind -ceq 'companion') { 'moddedmc-companion' } else { 'moddedmc_testkit' }
    $expectedClass = if ($Kind -ceq 'companion') { 'dev/moddedmc/companion/Companion.class' } else { 'dev/moddedmc/testkit/Testkit.class' }
    $expectedEntrypoint = if ($Kind -ceq 'companion') { 'dev.moddedmc.companion.Companion' } else { 'dev.moddedmc.testkit.Testkit' }
    $entrypointType = if ($Kind -ceq 'companion') { 'client' } else { 'fabric-client-gametest' }
    $expectedVersion = if ($Kind -ceq 'companion') { $Manifest.companion_version } else { $Manifest.testkit_version }
    $zip = [IO.Compression.ZipFile]::OpenRead($Path)
    try {
        $entries = @($zip.Entries | Where-Object { $_.FullName -ieq 'fabric.mod.json' })
        $classes = @($zip.Entries | Where-Object { $_.FullName -ieq $expectedClass })
        if ($entries.Count -ne 1 -or $entries[0].FullName -cne 'fabric.mod.json' -or
                $classes.Count -ne 1 -or $classes[0].FullName -cne $expectedClass -or $classes[0].Length -le 0) {
            throw "Client bundle $Kind JAR lacks its unique metadata or entrypoint class."
        }
        $metadata = (Get-ClientBundleEntryText $entries[0] 128KB) | ConvertFrom-Json
        if ($metadata.id -isnot [string] -or $metadata.version -isnot [string] -or
                $metadata.environment -isnot [string] -or $metadata.depends.minecraft -isnot [string] -or
                $metadata.depends.fabricloader -isnot [string] -or $metadata.depends.java -isnot [string] -or
                $metadata.id -cne $expectedId -or $metadata.version -cne $expectedVersion -or
                $metadata.environment -cne 'client' -or $metadata.depends.minecraft -cne $Manifest.minecraft -or
                $metadata.depends.fabricloader -cne ">=$($Manifest.loader)" -or $metadata.depends.java -cne '>=25' -or
                @($metadata.entrypoints.$entrypointType) -cnotcontains $expectedEntrypoint) {
            throw "Client bundle $Kind JAR metadata does not match the declared stock runtime."
        }
    } finally { $zip.Dispose() }
}

function Import-ClientBundle([string]$Path, [string]$ExpectedHash, [string]$CompanionCommit,
        [string]$TestkitCommit, [string]$RunDir, $Runtime) {
    $ExpectedHash = $ExpectedHash.ToLowerInvariant()
    $CompanionCommit = $CompanionCommit.ToLowerInvariant()
    $TestkitCommit = $TestkitCommit.ToLowerInvariant()
    Assert-ClientBundleHex $ExpectedHash 64 'archive checksum'
    Assert-ClientBundleHex $CompanionCommit 40 'expected Companion commit'
    Assert-ClientBundleHex $TestkitCommit 40 'expected testkit commit'
    $path = Get-ClientBundlePlainPath $Path $false -ExclusiveArtifact
    $run = Get-ClientBundlePlainPath $RunDir $true
    $stream = [IO.File]::Open($path, [IO.FileMode]::Open, [IO.FileAccess]::Read, [IO.FileShare]::Read)
    try {
        if ($stream.Length -le 0 -or $stream.Length -gt 132MB) { throw 'Invalid client bundle archive size.' }
        if ((Get-ClientBundleStreamHash $stream) -cne $ExpectedHash) { throw 'Client bundle archive SHA-256 mismatch.' }
        $zip = [IO.Compression.ZipArchive]::new($stream, [IO.Compression.ZipArchiveMode]::Read, $true)
        try {
            if ($zip.Entries.Count -ne 3) { throw 'Client bundle must contain exactly three members.' }
            $members = @{}
            foreach ($name in @('bundle.json','companion.jar','testkit.jar')) {
                $entry = @($zip.Entries | Where-Object { $_.FullName -ieq $name })
                if ($entry.Count -ne 1 -or $entry[0].FullName -cne $name) {
                    throw 'Client bundle member names must be unique and exact.'
                }
                $members[$name] = $entry[0]
            }
            $manifestText = Get-ClientBundleEntryText $members['bundle.json'] 8KB
            $manifest = $manifestText | ConvertFrom-Json
            if ((ConvertTo-ClientBundleManifest $manifest) -cne $manifestText) {
                throw 'Client bundle manifest is not canonical.'
            }
            if ($manifest.companion_commit -cne $CompanionCommit -or $manifest.testkit_commit -cne $TestkitCommit) {
                throw 'Client bundle source commit mismatch.'
            }
            foreach ($key in @('minecraft','loader','loom','fabric_api')) {
                if ($manifest.$key -cne $Runtime.$key) { throw "Client bundle runtime mismatch: $key." }
            }
            if ($members['companion.jar'].Length -ne $manifest.companion_bytes -or
                    $members['testkit.jar'].Length -ne $manifest.testkit_bytes) { throw 'Client bundle member length mismatch.' }
            $stage = Join-Path $run 'client-bundle'
            $stage = New-ClientBundleFreshDirectory $stage
            foreach ($kind in @('companion','testkit')) {
                $jar = Join-Path $stage "$kind.jar"
                $readerStream = $members["$kind.jar"].Open()
                try {
                    $output = [IO.File]::Open($jar,[IO.FileMode]::CreateNew,[IO.FileAccess]::Write,[IO.FileShare]::None)
                    try { Copy-ClientBundleBytes $readerStream $output $members["$kind.jar"].Length 64MB }
                    finally { $output.Dispose() }
                } finally { $readerStream.Dispose() }
                $wanted = if ($kind -ceq 'companion') { $manifest.companion_sha256 } else { $manifest.testkit_sha256 }
                if ((Get-FileHash -LiteralPath $jar -Algorithm SHA256).Hash.ToLowerInvariant() -cne $wanted) {
                    throw "Client bundle $kind JAR SHA-256 mismatch."
                }
                Get-ClientBundleJarMetadata $jar $kind $manifest
                if ((Get-FileHash -LiteralPath $jar -Algorithm SHA256).Hash.ToLowerInvariant() -cne $wanted) {
                    throw "Client bundle $kind JAR changed during verification."
                }
            }
        } finally { $zip.Dispose() }
        if ((Get-ClientBundleStreamHash $stream) -cne $ExpectedHash) { throw 'Client bundle archive changed during verification.' }
    } finally { $stream.Dispose() }
    $receipt = [ordered]@{
        schema = 1
        origin = 'prebuilt-bundle'
        bundle_sha256 = $ExpectedHash
        companion_commit = $manifest.companion_commit
        testkit_commit = $manifest.testkit_commit
        companion_input_sha256 = $manifest.companion_input_sha256
        testkit_input_sha256 = $manifest.testkit_input_sha256
        companion_sha256 = $manifest.companion_sha256
        testkit_sha256 = $manifest.testkit_sha256
        companion_version = $manifest.companion_version
        testkit_version = $manifest.testkit_version
        minecraft = $manifest.minecraft
        loader = $manifest.loader
        loom = $manifest.loom
        fabric_api = $manifest.fabric_api
    }
    $receiptPath = Join-Path $run 'client-bundle.json'
    $receiptBytes = [Text.UTF8Encoding]::new($false).GetBytes(($receipt | ConvertTo-Json -Compress))
    $out = [IO.File]::Open($receiptPath,[IO.FileMode]::CreateNew,[IO.FileAccess]::Write,[IO.FileShare]::None)
    try { $out.Write($receiptBytes,0,$receiptBytes.Length) } finally { $out.Dispose() }
    return [pscustomobject]@{
        Receipt = [pscustomobject]$receipt
        CompanionJar = Join-Path $stage 'companion.jar'
        TestkitJar = Join-Path $stage 'testkit.jar'
    }
}

# Copy only trusted launcher configuration from the current checkout, never
# from the input bundle. The fresh project intentionally has no source tree.
function New-ClientBundleLaunchProject([string]$Root, [string]$RunDir) {
    $run = Get-ClientBundlePlainPath $RunDir $true
    $source = Join-Path $Root 'client-testkit'
    $null = Get-ClientBundlePlainPath $source $true
    $project = Join-Path $run 'prebuilt-client'
    $project = New-ClientBundleFreshDirectory $project
    foreach ($name in @('build.gradle','settings.gradle','gradle.properties')) {
        $from = Get-ClientBundlePlainPath (Join-Path $source $name) $false
        $to = Join-Path $project $name
        [IO.File]::Copy($from, $to, $false)
    }
    return $project
}

function New-ClientBundleArchive([string]$OutputPath, [string]$CompanionJar, [string]$TestkitJar, $Manifest) {
    if (-not [IO.Path]::IsPathRooted($OutputPath) -or
            ($env:OS -eq 'Windows_NT' -and $OutputPath -notmatch '^[A-Za-z]:[\\/]')) {
        throw 'Client bundle output must be an explicit absolute local path.'
    }
    $output = [IO.Path]::GetFullPath($OutputPath)
    $parent = Get-ClientBundlePlainPath (Split-Path $output -Parent) $true
    if (Test-Path -LiteralPath $output) { throw 'Refusing to overwrite an existing client bundle.' }
    $companion = Get-ClientBundlePlainPath $CompanionJar $false -ExclusiveArtifact
    $testkit = Get-ClientBundlePlainPath $TestkitJar $false -ExclusiveArtifact
    $manifestText = ConvertTo-ClientBundleManifest $Manifest
    $manifestBytes = [Text.UTF8Encoding]::new($false).GetBytes($manifestText)
    Get-ClientBundleJarMetadata $companion 'companion' $Manifest
    Get-ClientBundleJarMetadata $testkit 'testkit' $Manifest
    $temporary = Join-Path $parent ('.client-bundle-' + [guid]::NewGuid().ToString('N') + '.tmp')
    try {
        $destination = [IO.File]::Open($temporary, [IO.FileMode]::CreateNew, [IO.FileAccess]::Write, [IO.FileShare]::None)
        try {
            $archive = [IO.Compression.ZipArchive]::new($destination, [IO.Compression.ZipArchiveMode]::Create, $true)
            try {
                $entry = $archive.CreateEntry('bundle.json', [IO.Compression.CompressionLevel]::Optimal)
                $writer = $entry.Open()
                try { $writer.Write($manifestBytes,0,$manifestBytes.Length) } finally { $writer.Dispose() }
                foreach ($kind in @('companion','testkit')) {
                    $path = if ($kind -ceq 'companion') { $companion } else { $testkit }
                    $wanted = if ($kind -ceq 'companion') { $Manifest.companion_sha256 } else { $Manifest.testkit_sha256 }
                    $length = if ($kind -ceq 'companion') { $Manifest.companion_bytes } else { $Manifest.testkit_bytes }
                    $reader = [IO.File]::Open($path, [IO.FileMode]::Open, [IO.FileAccess]::Read, [IO.FileShare]::Read)
                    try {
                        if ($reader.Length -ne $length -or (Get-ClientBundleStreamHash $reader) -cne $wanted) {
                            throw "Client bundle $kind artifact changed before packaging."
                        }
                        $entry = $archive.CreateEntry("$kind.jar", [IO.Compression.CompressionLevel]::Optimal)
                        $writer = $entry.Open()
                        try { Copy-ClientBundleBytes $reader $writer $length 64MB } finally { $writer.Dispose() }
                        if ((Get-ClientBundleStreamHash $reader) -cne $wanted) {
                            throw "Client bundle $kind artifact changed during packaging."
                        }
                    } finally { $reader.Dispose() }
                }
            } finally { $archive.Dispose() }
        } finally { $destination.Dispose() }
        $reader = [IO.File]::Open($temporary, [IO.FileMode]::Open, [IO.FileAccess]::Read, [IO.FileShare]::Read)
        try {
            if ($reader.Length -le 0 -or $reader.Length -gt 132MB) { throw 'Client bundle archive is too large.' }
            $hash = Get-ClientBundleStreamHash $reader
        } finally { $reader.Dispose() }
        [IO.File]::Move($temporary, $output)
        return [pscustomobject]@{
            path = $output
            bundle_sha256 = $hash
            companion_commit = $Manifest.companion_commit
            testkit_commit = $Manifest.testkit_commit
        }
    } finally {
        if ([IO.File]::Exists($temporary)) { [IO.File]::Delete($temporary) }
    }
}
