# Local freshness and isolated per-run Companion artifact receipts.
# This is not a signature or authorization to trust a downloaded JAR.
function Get-CompanionTextHash([string]$Text) {
    $sha = [Security.Cryptography.SHA256]::Create()
    try {
        return [BitConverter]::ToString($sha.ComputeHash([Text.Encoding]::UTF8.GetBytes($Text))).Replace('-', '').ToLowerInvariant()
    } finally { $sha.Dispose() }
}

function Get-CompanionFileHash([string]$Path) {
    return (Get-FileHash -LiteralPath $Path -Algorithm SHA256).Hash.ToLowerInvariant()
}

function Get-OptionalCompanionItem([string]$Path) {
    try { return (Get-Item -LiteralPath $Path -Force -ErrorAction Stop) }
    catch [System.Management.Automation.ItemNotFoundException] { return $null }
}

function Assert-CompanionPlainItem([string]$Path, [bool]$Directory, [switch]$Optional) {
    $item = Get-OptionalCompanionItem $Path
    if ($null -eq $item) {
        if ($Optional) { return }
        throw "Missing Companion input: $Path"
    }
    if (($item.Attributes -band [IO.FileAttributes]::ReparsePoint) -or
            $item.PSIsContainer -ne $Directory) {
        throw "Companion input is linked or has an unexpected type: $Path"
    }
}

function Test-CompanionStockDistributionContext([string]$CompanionDir, [string]$GradleHome) {
    $gradle = Join-Path $CompanionDir 'gradle'
    $wrapper = Join-Path $gradle 'wrapper'
    $properties = Join-Path $wrapper 'gradle-wrapper.properties'
    Assert-CompanionPlainItem $gradle $true
    Assert-CompanionPlainItem $wrapper $true
    Assert-CompanionPlainItem $properties $false
    $lines = @(Get-Content -LiteralPath $properties)
    foreach ($setting in @('distributionBase=GRADLE_USER_HOME', 'distributionPath=wrapper/dists',
            'zipStoreBase=GRADLE_USER_HOME', 'zipStorePath=wrapper/dists')) {
        $prefix = $setting.Split('=')[0] + '='
        $entries = @($lines | Where-Object { $_.StartsWith($prefix, [StringComparison]::Ordinal) })
        if ($entries.Count -ne 1 -or $entries[0] -cne $setting) { return $false }
    }
    $urls = @($lines | Where-Object { $_.StartsWith('distributionUrl=', [StringComparison]::Ordinal) })
    if ($urls.Count -ne 1) { return $false }
    $archive = [regex]::Match($urls[0], '^distributionUrl=https\\://downloads\.gradle\.org/distributions/(gradle-[0-9][A-Za-z0-9.-]*-(?:bin|all))\.zip$')
    if (-not $archive.Success) { return $false }
    $checksums = @($lines | Where-Object { $_.StartsWith('distributionSha256Sum=', [StringComparison]::Ordinal) })
    if ($checksums.Count -ne 1 -or $checksums[0] -cnotmatch '^distributionSha256Sum=[0-9a-fA-F]{64}$') { return $false }
    # Check only installations for this declared wrapper distribution. A
    # stock Gradle init.d directory may contain a README, not executable scripts.
    $cursor = $GradleHome
    foreach ($part in @('wrapper', 'dists', $archive.Groups[1].Value)) {
        $cursor = Join-Path $cursor $part
        $item = Get-OptionalCompanionItem $cursor
        if ($null -eq $item) { return $true } # not installed yet
        if (-not $item.PSIsContainer -or ($item.Attributes -band [IO.FileAttributes]::ReparsePoint)) {
            return $false
        }
    }
    foreach ($distribution in Get-ChildItem -LiteralPath $cursor -Directory -Force) {
        if ($distribution.Attributes -band [IO.FileAttributes]::ReparsePoint) { return $false }
        foreach ($installed in Get-ChildItem -LiteralPath $distribution.FullName -Directory -Force) {
            if ($installed.Attributes -band [IO.FileAttributes]::ReparsePoint) { return $false }
            $init = Get-OptionalCompanionItem (Join-Path $installed.FullName 'init.d')
            if ($null -eq $init) { continue }
            if (-not $init.PSIsContainer -or ($init.Attributes -band [IO.FileAttributes]::ReparsePoint)) {
                return $false
            }
            foreach ($script in Get-ChildItem -LiteralPath $init.FullName -Force) {
                if (($script.Attributes -band [IO.FileAttributes]::ReparsePoint) -or
                        $script.Name -match '\.gradle(?:\.kts)?$') { return $false }
            }
        }
    }
    return $true
}

function Get-CompanionBuildContext([string]$CompanionDir, [string]$JavaHome, [string]$JavaVersion, [bool]$Offline) {
    $gradleHome = $env:GRADLE_USER_HOME
    if (-not $gradleHome) {
        $gradleHome = Join-Path ([Environment]::GetFolderPath('UserProfile')) '.gradle'
    }
    $cacheable = [IO.Path]::IsPathRooted($gradleHome)
    if ($cacheable) {
        $gradleHome = [IO.Path]::GetFullPath($gradleHome)
        # Do not read personal Gradle configuration or environment override values.
        # Any of these can change the effective build independently of the checkout.
        try {
            foreach ($config in @('gradle.properties', 'init.gradle', 'init.gradle.kts', 'init.d')) {
                if (Get-OptionalCompanionItem (Join-Path $gradleHome $config)) { $cacheable = $false }
            }
        } catch { $cacheable = $false }
    }
    foreach ($name in [Environment]::GetEnvironmentVariables().Keys) {
        if ($name.StartsWith('ORG_GRADLE_PROJECT_', [StringComparison]::OrdinalIgnoreCase) -or
                $name -in @('JAVA_TOOL_OPTIONS', 'JDK_JAVA_OPTIONS', '_JAVA_OPTIONS', 'JAVA_OPTS', 'GRADLE_OPTS')) {
            $cacheable = $false
        }
    }
    if ($cacheable) {
        try {
            $homeItem = Get-OptionalCompanionItem $gradleHome
            if ($homeItem -and (-not $homeItem.PSIsContainer -or
                    ($homeItem.Attributes -band [IO.FileAttributes]::ReparsePoint))) {
                $cacheable = $false
            }
            if ($cacheable -and -not (Test-CompanionStockDistributionContext $CompanionDir $gradleHome)) {
                $cacheable = $false
            }
        } catch { $cacheable = $false } # uncertainty is never a cache hit
    }
    # The elapsed prefix of these HotSpot container diagnostics varies across
    # otherwise identical java -version invocations. Keep both diagnostic
    # bodies, every path and all version/JVM text in the opaque context key.
    $versionIdentity = $JavaVersion.Trim() -creplace (
        '(?m)^\[\d+\.\d{3}s\](?=\[warning\]\[os,container\] Cgroup (?:memory|cpu) controller path at ''[^''\r\n]+'' seems to have moved to ''[^''\r\n]+'', detected limits won''t be accurate\r?$)'
    ), '[elapsed]'
    # The context key is opaque; an overridden JVM's version output can include
    # its options, and neither those options nor home paths belong in a report.
    $key = Get-CompanionTextHash (([ordered]@{
        schema = 1
        java_home = [IO.Path]::GetFullPath($JavaHome)
        java_version = $versionIdentity
        gradle_home = $gradleHome
        offline = $Offline
        cacheable = $cacheable
    } | ConvertTo-Json -Compress))
    return [pscustomobject]@{ Key = $key; Cacheable = $cacheable }
}

function Get-CompanionInputFingerprint([string]$CompanionDir, [string]$ContextKey) {
    $root = [IO.Path]::GetFullPath($CompanionDir).TrimEnd([char[]]@('/', '\'))
    Assert-CompanionPlainItem $root $true
    $records = [Collections.Generic.List[string]]::new()
    $records.Add("context $ContextKey")
    $pending = [Collections.Generic.Stack[string]]::new()
    $pending.Push($root)
    $bytes = [long]0
    while ($pending.Count) {
        $directory = $pending.Pop()
        foreach ($item in Get-ChildItem -LiteralPath $directory -Force) {
            # Only root-level generated directories are omitted, not source files
            # with these names. Include wrapper JAR/properties, build scripts,
            # all source/resources and any extra unignored build configuration.
            if ($directory -ceq $root -and @('.git', '.gradle', 'build', 'run', 'logs') -ccontains $item.Name) {
                continue
            }
            if ($item.Attributes -band [IO.FileAttributes]::ReparsePoint) {
                throw "Companion input contains a link: $($item.FullName)"
            }
            $relative = $item.FullName.Substring($root.Length + 1).Replace('\', '/')
            $pathKey = [Convert]::ToBase64String([Text.Encoding]::UTF8.GetBytes($relative))
            if ($item.PSIsContainer) {
                $records.Add("directory $pathKey")
                $pending.Push($item.FullName)
            } else {
                $bytes += $item.Length
                if ($item.Length -gt 64MB -or $bytes -gt 512MB) {
                    throw 'Companion source/config input exceeds the local fingerprint size bound.'
                }
                $records.Add("file $pathKey $(Get-CompanionFileHash $item.FullName)")
            }
            if ($records.Count -gt 20000) { throw 'Companion source/config input has too many entries.' }
        }
    }
    [string[]]$ordered = $records.ToArray()
    [Array]::Sort($ordered, [StringComparer]::Ordinal)
    return (Get-CompanionTextHash ($ordered -join [char]10))
}

function Get-CompanionProjectProperty([string[]]$Lines, [string]$Name) {
    $prefix = "$Name="
    $propertyLines = @($Lines | Where-Object { $_.StartsWith($prefix, [StringComparison]::Ordinal) })
    if ($propertyLines.Count -ne 1) { throw "Expected one Companion project property: $Name" }
    $value = $propertyLines[0].Substring($prefix.Length)
    if ($value -cnotmatch '^[A-Za-z0-9][A-Za-z0-9._+-]{0,63}$') {
        throw "Invalid Companion project property: $Name"
    }
    return $value
}

function Get-CompanionExpectedMetadata([string]$CompanionDir) {
    $propsPath = Join-Path $CompanionDir 'gradle.properties'
    $sourcePath = Join-Path $CompanionDir 'src/main/resources/fabric.mod.json'
    Assert-CompanionPlainItem $propsPath $false
    Assert-CompanionPlainItem $sourcePath $false
    $props = @(Get-Content -LiteralPath $propsPath)
    $version = Get-CompanionProjectProperty $props 'version'
    $minecraft = Get-CompanionProjectProperty $props 'minecraft_version'
    $loader = Get-CompanionProjectProperty $props 'loader_version'
    $source = Get-Content -LiteralPath $sourcePath -Raw | ConvertFrom-Json
    if ($source.id -cne 'moddedmc-companion' -or
            ($source.version -cne ('$' + '{version}') -and $source.version -cne $version) -or
            $source.depends.minecraft -cne $minecraft -or
            $source.depends.fabricloader -cne ">=$loader" -or $source.depends.java -cne '>=25' -or
            @($source.entrypoints.client) -cnotcontains 'dev.moddedmc.companion.Companion') {
        throw 'Companion source metadata does not match the supported stock client artifact.'
    }
    return [pscustomobject]@{
        id = $source.id
        version = $version
        minecraft = $minecraft
        loader = $source.depends.fabricloader
        java = $source.depends.java
    }
}

function Enter-CompanionArtifactLock([string]$CompanionDir, [int]$TimeoutMilliseconds = 120000) {
    Assert-CompanionPlainItem $CompanionDir $true
    $build = Join-Path $CompanionDir 'build'
    Assert-CompanionPlainItem $build $true -Optional
    [void][IO.Directory]::CreateDirectory($build)
    Assert-CompanionPlainItem $build $true
    $lock = Join-Path $build '.moddedmc-client-jar.lock'
    $watch = [Diagnostics.Stopwatch]::StartNew()
    do {
        Assert-CompanionPlainItem $lock $false -Optional
        try {
            return [IO.File]::Open($lock, [IO.FileMode]::OpenOrCreate, [IO.FileAccess]::ReadWrite, [IO.FileShare]::None)
        } catch [IO.IOException] {
            if ($watch.ElapsedMilliseconds -ge $TimeoutMilliseconds) {
                throw 'Timed out waiting for the shared Companion build in this checkout.'
            }
            Start-Sleep -Milliseconds 100
        }
    } while ($true)
}

function Get-CompanionArtifactPaths([string]$CompanionDir, $Expected) {
    $build = Join-Path $CompanionDir 'build'
    $libs = Join-Path $build 'libs'
    Assert-CompanionPlainItem $build $true
    Assert-CompanionPlainItem $libs $true -Optional
    $jar = Join-Path $libs "moddedmc-companion-$($Expected.version).jar"
    $receipt = "$jar.freshness.json"
    Assert-CompanionPlainItem $jar $false -Optional
    Assert-CompanionPlainItem $receipt $false -Optional
    return [pscustomobject]@{ Jar = $jar; Receipt = $receipt }
}

function Get-CompanionArtifactRecord([string]$JarPath, [string]$InputSha, $Expected) {
    Assert-CompanionPlainItem $JarPath $false
    $hash = Get-CompanionFileHash $JarPath
    Add-Type -AssemblyName System.IO.Compression.FileSystem
    $zip = [IO.Compression.ZipFile]::OpenRead($JarPath)
    try {
        $entries = @($zip.Entries | Where-Object { $_.FullName -ieq 'fabric.mod.json' })
        $classes = @($zip.Entries | Where-Object { $_.FullName -ieq 'dev/moddedmc/companion/Companion.class' })
        if ($entries.Count -ne 1 -or $entries[0].FullName -cne 'fabric.mod.json' -or
                $entries[0].Length -gt 128KB -or $classes.Count -ne 1 -or
                $classes[0].FullName -cne 'dev/moddedmc/companion/Companion.class' -or $classes[0].Length -le 0) {
            throw 'Companion JAR is missing unique Fabric metadata or its client entrypoint class.'
        }
        $reader = [IO.StreamReader]::new($entries[0].Open())
        try { $metadata = $reader.ReadToEnd() | ConvertFrom-Json }
        finally { $reader.Dispose() }
        if ($metadata.id -cne $Expected.id -or $metadata.version -cne $Expected.version -or
                $metadata.depends.minecraft -cne $Expected.minecraft -or
                $metadata.depends.fabricloader -cne $Expected.loader -or
                $metadata.depends.java -cne $Expected.java -or
                @($metadata.entrypoints.client) -cnotcontains 'dev.moddedmc.companion.Companion') {
            throw 'Companion JAR generated metadata does not match its source/version.'
        }
    } finally { $zip.Dispose() }
    if ((Get-CompanionFileHash $JarPath) -cne $hash) {
        throw 'Companion JAR changed during verification.'
    }
    return [pscustomobject][ordered]@{
        schema = 1
        input_sha256 = $InputSha
        jar_sha256 = $hash
        id = $Expected.id
        version = $Expected.version
        minecraft = $Expected.minecraft
    }
}

function Get-VerifiedCompanionReceipt($Paths, [string]$InputSha, $Expected, [bool]$Cacheable, [switch]$ForceRebuild) {
    if (-not $Cacheable -or $ForceRebuild) { return $null }
    if (-not (Test-Path -LiteralPath $Paths.Jar -PathType Leaf) -or
            -not (Test-Path -LiteralPath $Paths.Receipt -PathType Leaf)) { return $null }
    # A malformed or stale receipt is a cache miss. Structural path checks have
    # already run outside this fallback; a linked output is not a build target.
    try {
        Assert-CompanionPlainItem $Paths.Receipt $false
        if ((Get-Item -LiteralPath $Paths.Receipt).Length -gt 16KB) { return $null }
        $receipt = Get-Content -LiteralPath $Paths.Receipt -Raw | ConvertFrom-Json
        if ($receipt.schema -ne 1 -or $receipt.input_sha256 -cne $InputSha -or
                $receipt.jar_sha256 -cnotmatch '^[0-9a-f]{64}$') { return $null }
        $actual = Get-CompanionArtifactRecord $Paths.Jar $InputSha $Expected
        if ($actual.jar_sha256 -cne $receipt.jar_sha256 -or $actual.id -cne $receipt.id -or
                $actual.version -cne $receipt.version -or $actual.minecraft -cne $receipt.minecraft) {
            return $null
        }
        return $actual
    } catch { return $null }
}

function Write-CompanionReceipt([string]$ReceiptPath, $Record) {
    $directory = Split-Path $ReceiptPath -Parent
    Assert-CompanionPlainItem $directory $true
    Assert-CompanionPlainItem $ReceiptPath $false -Optional
    $temporary = Join-Path $directory ('.companion-receipt-' + [guid]::NewGuid().ToString('N') + '.tmp')
    try {
        [IO.File]::WriteAllText($temporary, ($Record | ConvertTo-Json -Compress), [Text.UTF8Encoding]::new($false))
        if (Test-Path -LiteralPath $ReceiptPath) {
            [IO.File]::Replace($temporary, $ReceiptPath, [NullString]::Value)
        } else {
            [IO.File]::Move($temporary, $ReceiptPath)
        }
    } finally {
        if (Test-Path -LiteralPath $temporary) { [IO.File]::Delete($temporary) }
    }
}

function Copy-CompanionArtifactForRun([string]$JarPath, [string]$RunDir, $Record) {
    Assert-CompanionPlainItem $JarPath $false
    Assert-CompanionPlainItem $RunDir $true
    $destination = Join-Path $RunDir "moddedmc-companion-$($Record.version).jar"
    [IO.File]::Copy($JarPath, $destination, $false)
    Assert-CompanionPlainItem $destination $false
    if ((Get-CompanionFileHash $destination) -cne $Record.jar_sha256) {
        throw 'Staged Companion JAR differs from the verified artifact.'
    }
    return $destination
}
