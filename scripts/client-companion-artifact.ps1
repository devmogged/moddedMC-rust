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

function Test-CompanionRuntimeMirrorFiles([string]$Mirror, $Rows) {
    if (-not [IO.Path]::IsPathFullyQualified($Mirror) -or [IO.Path]::GetFullPath($Mirror) -cne $Mirror -or
            $Mirror -cne $Mirror.TrimEnd([char[]]@('/', '\')) -or $Mirror -ceq [IO.Path]::GetPathRoot($Mirror)) {
        throw 'Stock runtime mirror must be a canonical absolute directory.'
    }
    for ($cursor = $Mirror; $cursor; $cursor = Split-Path $cursor -Parent) {
        Assert-CompanionPlainItem $cursor $true
        if ($cursor -ceq [IO.Path]::GetPathRoot($cursor)) { break }
    }
    $directories = [Collections.Generic.HashSet[string]]::new([StringComparer]::Ordinal)
    [void]$directories.Add($Mirror)
    $files = [Collections.Generic.Dictionary[string,object]]::new([StringComparer]::Ordinal)
    foreach ($row in $Rows) {
        $relative = [string]$row.path
        if ($relative -cnotmatch '^[A-Za-z0-9_.+()-]+(?:/[A-Za-z0-9_.+()-]+)+$' -or
                @($relative.Split('/') | Where-Object { $_ -in @('.', '..') }).Count) {
            throw 'Unexpected reviewed stock runtime mirror path.'
        }
        $path = Join-Path $Mirror $relative
        $files.Add($path, $row)
        for ($parent = Split-Path $path -Parent; $parent -cne $Mirror; $parent = Split-Path $parent -Parent) {
            if (-not $parent -or $parent.Length -le $Mirror.Length) { throw 'Unexpected runtime mirror parent path.' }
            [void]$directories.Add($parent)
        }
    }
    $seen = [Collections.Generic.HashSet[string]]::new([StringComparer]::Ordinal)
    foreach ($directory in ($directories | Sort-Object Length)) {
        Assert-CompanionPlainItem $directory $true
        foreach ($entry in [IO.Directory]::EnumerateFileSystemEntries($directory)) {
            $item = Get-Item -LiteralPath $entry -Force
            if ($item.Attributes -band [IO.FileAttributes]::ReparsePoint) {
                throw 'Linked input in reviewed stock runtime mirror.'
            }
            if ($item.PSIsContainer) {
                if (-not $directories.Contains($item.FullName)) { throw 'Unexpected stock runtime mirror directory.' }
                continue
            }
            if (-not $files.ContainsKey($item.FullName)) { throw 'Unexpected stock runtime mirror file.' }
            $row = $files[$item.FullName]
            if ($item.Length -ne $row.bytes -or (Get-CompanionFileHash $item.FullName) -cne $row.sha256 -or
                    -not $seen.Add($item.FullName)) {
                throw 'Changed reviewed stock runtime mirror file.'
            }
        }
    }
    if ($seen.Count -ne $files.Count) { throw 'Incomplete reviewed stock runtime mirror.' }
}

function Get-CurrentStockRuntimeMirrorIdentity([string]$CompanionDir, [bool]$Offline) {
    $mirror = [Environment]::GetEnvironmentVariable('MMC_CLIENT_LINUX_NATIVES_REPO')
    $pin = [Environment]::GetEnvironmentVariable('MMC_CLIENT_LINUX_NATIVES_SHA256')
    if ($null -eq $mirror -and $null -eq $pin) { return }
    if ($pin -ceq '755d781765e4b2ac5530494373f619fa64fef7c5e68e40f206dff2b1e8e9dc8e') {
        $properties = Join-Path $CompanionDir 'gradle.properties'
        Assert-CompanionPlainItem $properties $false
        if ((Get-CompanionProjectProperty @(Get-Content -LiteralPath $properties) 'minecraft_version') -cne '26.3') {
            throw 'Historical Linux native mirror pin does not match the source Minecraft release.'
        }
        return
    }
    if (-not $mirror -or $pin -cne '63b0d2864f96c586761cd4fb7a48e82e6b90a76021757fb8bfbb8a8811d2565a' -or -not $Offline -or -not $IsLinux -or
            [Runtime.InteropServices.RuntimeInformation]::OSArchitecture -ne [Runtime.InteropServices.Architecture]::X64) {
        throw 'Use the exact reviewed 26.4.1 Linux runtime mirror with offline stock.'
    }
    $root = Split-Path $CompanionDir -Parent
    foreach ($project in @('companion', 'client-testkit')) {
        Assert-CompanionPlainItem (Join-Path $root $project) $true
        $properties = Join-Path $root "$project/gradle.properties"
        Assert-CompanionPlainItem $properties $false
        if ((Get-CompanionProjectProperty @(Get-Content -LiteralPath $properties) 'minecraft_version') -cne '26.4.1') {
            throw 'Stock runtime mirror pin does not match the source Minecraft release.'
        }
    }
    if ($env:MODDEDMC_TESTKIT_RIGS -eq '1' -or
            $null -ne [Environment]::GetEnvironmentVariable('MODDEDMC_TESTKIT_EXTRA_MODS') -or
            $null -ne [Environment]::GetEnvironmentVariable('MODDEDMC_TESTKIT_PREBUILT_JAR')) {
        throw 'The reviewed 26.4.1 runtime mirror is for ordinary source builds only.'
    }
    $manifestPath = Join-Path $root 'scripts/stock-runtime-mirror-26.4.1.json'
    Assert-CompanionPlainItem (Split-Path $manifestPath -Parent) $true
    Assert-CompanionPlainItem $manifestPath $false
    if ((Get-Item -LiteralPath $manifestPath).Length -ne 46631) { throw 'Changed reviewed runtime mirror manifest.' }
    $raw = [IO.File]::ReadAllBytes($manifestPath)
    $sha = [Security.Cryptography.SHA256]::Create()
    try {
        $actualPin = [BitConverter]::ToString($sha.ComputeHash($raw)).Replace('-', '').ToLowerInvariant()
    } finally { $sha.Dispose() }
    if ($actualPin -cne $pin) { throw 'Changed reviewed runtime mirror manifest.' }
    $manifest = [Text.Encoding]::UTF8.GetString($raw) | ConvertFrom-Json
    if ($manifest.format -ne 1 -or $manifest.minecraft -cne '26.4.1' -or
            $manifest.platform -cne 'linux-amd64' -or $manifest.files.Count -ne 197) {
        throw 'Unexpected reviewed stock runtime mirror closure.'
    }
    Test-CompanionRuntimeMirrorFiles $mirror $manifest.files
    return (Get-CompanionTextHash "$pin`n$mirror")
}

function Get-CompanionBuildContext([string]$CompanionDir, [string]$JavaHome, [string]$JavaVersion, [bool]$Offline) {
    $runtimeMirror = Get-CurrentStockRuntimeMirrorIdentity $CompanionDir $Offline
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
    $context = [ordered]@{
        schema = 1
        java_home = [IO.Path]::GetFullPath($JavaHome)
        java_version = $versionIdentity
        gradle_home = $gradleHome
        offline = $Offline
        cacheable = $cacheable
    }
    if ($runtimeMirror) { $context['runtime_mirror'] = $runtimeMirror }
    $key = Get-CompanionTextHash ($context | ConvertTo-Json -Compress)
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

function Get-StockOfflineGradleArgs([string]$Root, [bool]$Windows) {
    $gradleHome = $env:GRADLE_USER_HOME
    if (-not $gradleHome -or
            ($windows -and [IO.Path]::GetPathRoot($gradleHome) -notlike '[A-Za-z]:?') -or
            ($IsLinux -and -not [IO.Path]::IsPathFullyQualified($gradleHome)) -or
            -not (Test-Path -LiteralPath (Join-Path $gradleHome 'caches') -PathType Container)) {
        throw 'Offline client requires an approved, provisioned GRADLE_USER_HOME.'
    }
    $gradleHome = [IO.Path]::GetFullPath($gradleHome)
    foreach ($init in @('init.gradle', 'init.gradle.kts', 'init.d')) {
        if (Test-Path -LiteralPath (Join-Path $gradleHome $init)) {
            throw 'Offline client rejects Gradle initialization overrides.'
        }
    }
    # The wrapper resolves its distribution before processing --offline.
    # This is the wrapper's exact URL-derived install directory, not a mirror.
    $wrapperProperties = Join-Path $root 'companion/gradle/wrapper/gradle-wrapper.properties'
    $expected = @(
        'distributionBase=GRADLE_USER_HOME',
        'distributionPath=wrapper/dists',
        'distributionUrl=https\://downloads.gradle.org/distributions/gradle-9.9.1-bin.zip',
        'zipStoreBase=GRADLE_USER_HOME',
        'zipStorePath=wrapper/dists',
        'distributionSha256Sum=d8a18a7a841dd5df825d35a685fad6f2d7f12ac0c280e57b67c27b4a520ba228'
    )
    $settings = @(Get-Content -LiteralPath $wrapperProperties)
    foreach ($setting in $expected) {
        $name = $setting.Split('=')[0]
        $entriesForKey = @($settings | Where-Object { $_.StartsWith($name + '=', [StringComparison]::Ordinal) })
        if ($entriesForKey.Count -ne 1 -or $entriesForKey[0] -cne $setting) {
            throw "Offline client wrapper pin changed: $name."
        }
    }
    $dist = Join-Path $gradleHome 'wrapper/dists/gradle-9.9.1-bin/3ls9ph24bttoftw55f7whsyo0'
    $marker = Join-Path $dist 'gradle-9.9.1-bin.zip.ok'
    $dirs = @(Get-ChildItem -LiteralPath $dist -Directory -Force -ErrorAction SilentlyContinue)
    if (-not (Test-Path -LiteralPath $marker -PathType Leaf) -or $dirs.Count -ne 1 -or
            $dirs[0].Name -cne 'gradle-9.9.1' -or
            -not (Test-Path -LiteralPath (Join-Path $dirs[0].FullName 'lib/gradle-launcher-9.9.1.jar') -PathType Leaf)) {
        throw 'Offline client requires the verified installed Gradle 9.9.1 wrapper distribution.'
    }
    return @('--gradle-user-home', $gradleHome, '--offline', '-Dorg.gradle.java.installations.auto-download=false')
}

function Get-StockJavaVersion([string]$Java) {
    $previousPreference = $ErrorActionPreference
    try {
        $ErrorActionPreference = 'Continue'
        $version = (& $java -version 2>&1 | Out-String)
        $code = $LASTEXITCODE
    } finally { $ErrorActionPreference = $previousPreference }
    if ($code -ne 0 -or $version -notmatch 'version "25(?:\.|")') { throw 'Java 25 required.' }
    return $version
}

function Get-StockGradleArgs([string]$Wrapper, [string[]]$OfflineGradleArgs) {
    $daemonFlag = if ($env:MMC_CLIENT_GRADLE_DAEMON -eq '1') { @('--daemon') } else { @('--no-daemon') }
    # PowerShell unwraps a single pipeline result to a scalar string. Keep this
    # operand an array even with zero or one flag so '+' cannot concatenate argv.
    $jitFlag = @(if ($env:MMC_CLIENT_GRADLE_DAEMON -eq '1' -or $env:MMC_CLIENT_FULL_JIT -eq '1') { @() } else { @('-XX:TieredStopAtLevel=1') })
    return $jitFlag + @('-classpath', $wrapper, 'org.gradle.wrapper.GradleWrapperMain') + $daemonFlag + @(if ($jitFlag.Count -gt 0) { @('-Dorg.gradle.jvmargs=-Xmx2G -XX:TieredStopAtLevel=1', '-Dorg.gradle.vfs.watch=false') } else { @() }) + @('--console=plain') + $offlineGradleArgs
}

# The caller holds the checkout's artifact lock through pinning or staging.
function Get-StockCompanionBuild([string]$Companion, [string]$Jdk, [string]$Version, [bool]$Offline,
        [scriptblock]$Build, [string]$ExpectedSha) {
    $context = Get-CompanionBuildContext $companion $jdk $version $offline
    $inputSha = Get-CompanionInputFingerprint $companion $context.Key
    $expected = Get-CompanionExpectedMetadata $companion
    $paths = Get-CompanionArtifactPaths $companion $expected
    $record = Get-VerifiedCompanionReceipt $paths $inputSha $expected $context.Cacheable -ForceRebuild:($env:MMC_CLIENT_REBUILD_COMPANION -eq '1')
    $origin = 'local-cache'
    if ($null -eq $record) {
        $origin = 'gradle-build'
        # A missing/stale/unverifiable receipt requests a genuine rebuild,
        # not a Gradle up-to-date result for an unknown prior artifact.
        $paths = Get-CompanionArtifactPaths $companion $expected
        $code = & $Build @('--rerun-tasks', '--no-build-cache', '-p', $companion, 'jar')
        if ($code -ne 0) { throw "Companion Gradle jar build failed with exit code $code." }
        $afterContext = Get-CompanionBuildContext $companion $jdk $version $offline
        if ((Get-CompanionInputFingerprint $companion $afterContext.Key) -cne $inputSha) {
            throw 'Companion source or build context changed during the jar build.'
        }
        $paths = Get-CompanionArtifactPaths $companion $expected
        $record = Get-CompanionArtifactRecord $paths.Jar $inputSha $expected
        if ($context.Cacheable) { Write-CompanionReceipt $paths.Receipt $record }
    }
    if ($ExpectedSha -and ($ExpectedSha -cnotmatch '^[a-f0-9]{64}$' -or $ExpectedSha -cne $record.jar_sha256)) {
        throw 'Companion pin changed before client launch. Prepare a new stock cohort from the verified build.'
    }
    return [pscustomobject]@{ Jar = $paths.Jar; Record = $record; Origin = $origin; Cacheable = $context.Cacheable }
}
