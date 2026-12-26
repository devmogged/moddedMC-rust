# Launch an isolated, offline 26.3 client. The caller owns the graphical slot.
param(
    [Parameter(Mandatory)] [string]$RunDir,
    [ValidateRange(0, 65535)] [int]$Port = 0,
    [ValidatePattern('^[A-Za-z0-9_]{1,16}$')] [string]$Username = 'TestClient',
    [switch]$Uncapped,
    [string]$ConfigFixtureDir
)
$ErrorActionPreference = 'Stop'
. (Join-Path $PSScriptRoot 'client-graphics.ps1')
$pathComparison = if ($windows) { [StringComparison]::OrdinalIgnoreCase } else { [StringComparison]::Ordinal }
$directorySeparators = [char[]]@([IO.Path]::DirectorySeparatorChar, [IO.Path]::AltDirectorySeparatorChar)
$root = [IO.Path]::GetFullPath((Split-Path $PSScriptRoot -Parent))
$cache = Join-Path $root 'cache'
$offlineGradleArgs = @()
if ($env:MMC_CLIENT_OFFLINE -eq '1') {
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
    $offlineGradleArgs = @('--gradle-user-home', $gradleHome, '--offline', '-Dorg.gradle.java.installations.auto-download=false')
} elseif ($env:MMC_CLIENT_OFFLINE -and $env:MMC_CLIENT_OFFLINE -ne '0') {
    throw 'MMC_CLIENT_OFFLINE must be 0 or 1.'
}
if (-not [IO.Path]::IsPathRooted($RunDir)) { $RunDir = Join-Path $root $RunDir }
$RunDir = [IO.Path]::GetFullPath($RunDir).TrimEnd($directorySeparators)
$cachePrefix = $cache.TrimEnd($directorySeparators) + [IO.Path]::DirectorySeparatorChar
if (-not $RunDir.StartsWith($cachePrefix, $pathComparison) -or
        (Test-Path -LiteralPath $RunDir)) {
    throw 'Client requires a new run directory beneath cache/.'
}
$current = $RunDir
while ($true) {
    $item = Get-Item -LiteralPath $current -Force -ErrorAction SilentlyContinue
    if ($null -ne $item -and ($item.Attributes -band [IO.FileAttributes]::ReparsePoint)) {
        throw "Client run path contains a reparse point: $current"
    }
    if ($current.Equals($root, $pathComparison)) { break }
    $current = Split-Path $current -Parent
}
if ($env:MODDEDMC_TESTKIT_TOKEN -notmatch '^[0-9a-fA-F]{64,128}$') {
    throw 'Harness must supply a fresh token through the environment.'
}
$common = & git -C $root rev-parse --path-format=absolute --git-common-dir
if ($LASTEXITCODE -ne 0) { throw 'Cannot locate shared repository cache.' }
$sharedCache = Join-Path (Split-Path $common -Parent) 'cache'
$jdk = Join-Path $sharedCache 'jdk-25.0.5+8'
$javacFile = if ($windows) { 'bin/javac.exe' } else { 'bin/javac' }
$javaFile = if ($windows) { 'bin/java.exe' } else { 'bin/java' }
if (-not (Test-Path -LiteralPath (Join-Path $jdk $javacFile))) {
    if ($env:MMC_CLIENT_OFFLINE -eq '1') { throw 'Offline client requires the provisioned shared Java 25 JDK.' }
    $jdk = $env:JAVA_HOME
}
if (-not $jdk) { throw 'Minecraft 26.3 requires a Java 25 JDK.' }
$java = Join-Path $jdk $javaFile
if (-not (Test-Path -LiteralPath $java)) { throw 'Java executable not found.' }
$previousPreference = $ErrorActionPreference
try {
    $ErrorActionPreference = 'Continue'
    $version = (& $java -version 2>&1 | Out-String)
    $code = $LASTEXITCODE
} finally { $ErrorActionPreference = $previousPreference }
if ($code -ne 0 -or $version -notmatch 'version "25(?:\.|")') { throw 'Java 25 required.' }

[IO.Directory]::CreateDirectory((Split-Path $RunDir -Parent)) | Out-Null
New-Item -ItemType Directory -Path $RunDir | Out-Null
$game = Join-Path $RunDir 'game'
[IO.Directory]::CreateDirectory($game) | Out-Null
$language = 'en_us'
if ($ConfigFixtureDir) {
    # The harness creates a fresh sibling staging directory after resolving the
    # bounded fixture list under tests/. Keep the launcher's own new-run rule.
    $stage = [IO.Path]::GetFullPath($ConfigFixtureDir).TrimEnd($directorySeparators)
    $stageParent = Split-Path $stage -Parent
    if (-not $stageParent.Equals((Split-Path $RunDir -Parent), $pathComparison) -or
            (Split-Path $stage -Leaf) -notmatch '^client-config-[A-Za-z0-9]+$') {
        throw 'Client config fixture stage must be a harness-owned sibling directory.'
    }
    $stageItem = Get-Item -LiteralPath $stage -Force
    if (-not $stageItem.PSIsContainer -or ($stageItem.Attributes -band [IO.FileAttributes]::ReparsePoint)) {
        throw 'Client config fixture stage must be a regular directory.'
    }
    $entries = @(Get-ChildItem -LiteralPath $stage -Recurse -Force)
    if ($entries | Where-Object { $_.Attributes -band [IO.FileAttributes]::ReparsePoint }) {
        throw 'Client config fixture stage contains a reparse point.'
    }
    $files = @($entries | Where-Object { -not $_.PSIsContainer })
    if ($files.Count -gt 16 -or ($files | Where-Object { $_.Length -gt 64MB })) {
        throw 'Client config fixture stage exceeds the fixture bounds.'
    }
    $config = Join-Path $game 'config'
    foreach ($file in $files) {
        $relative = $file.FullName.Substring($stage.Length + 1)
        if ($relative -eq 'moddedmc-testkit-language.txt') {
            if ($file.Length -gt 32) { throw 'Oversized client language fixture.' }
            $language = [IO.File]::ReadAllText($file.FullName).Trim()
            if ($language -cnotmatch '^[a-z]{2,3}_[a-z]{2,4}$') { throw 'Invalid client language code.' }
            continue
        }
        $dest = Join-Path $config $relative
        [IO.Directory]::CreateDirectory((Split-Path $dest -Parent)) | Out-Null
        [IO.File]::Copy($file.FullName, $dest, $false)
    }
}
$fps = if ($Uncapped) { 260 } else { 60 }
[IO.File]::WriteAllText((Join-Path $game 'options.txt'), @"
version:5023
lang:$language
renderDistance:6
simulationDistance:6
maxFps:$fps
enableVsync:false
maxAnisotropyBit:2
textureFiltering:0
fullscreen:false
pauseOnLostFocus:false
onboardAccessibility:false
tutorialStep:none
narrator:0
narratorHotkey:false
realmsNotifications:false
telemetryOptInExtra:false
inGameNotification:false
bobView:false
guiScale:2
"@)
$env:JAVA_HOME = $jdk
$env:MODDEDMC_TESTKIT_RUN_DIR = $RunDir
$env:MODDEDMC_TESTKIT_PORT = [string]$Port
$env:MODDEDMC_TESTKIT_USERNAME = $Username
$env:MODDEDMC_TESTKIT_UNCAPPED = if ($Uncapped) { '1' } else { '0' }
$companion = Join-Path $root 'companion'
$wrapper = Join-Path $companion 'gradle/wrapper/gradle-wrapper.jar'
. (Join-Path $PSScriptRoot 'client-companion-artifact.ps1')
function Get-StockCompanionJar {
    # The lock covers only cooperating builds in this checkout. Each client
    # gets its own immutable copy before the shared artifact is unlocked.
    $lock = Enter-CompanionArtifactLock $companion
    try {
        [string]$commit = & git -C $root rev-parse --verify HEAD
        if ($LASTEXITCODE -ne 0 -or $commit -cnotmatch '^[0-9a-f]{40}$') {
            throw 'Cannot identify the Companion source checkout.'
        }
        $offline = $env:MMC_CLIENT_OFFLINE -eq '1'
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
            $code = Invoke-StockJava ($base + @('--rerun-tasks', '--no-build-cache', '-p', $companion, 'jar'))
            if ($code -ne 0) { throw "Companion Gradle jar build failed with exit code $code." }
            $afterContext = Get-CompanionBuildContext $companion $jdk $version $offline
            if ((Get-CompanionInputFingerprint $companion $afterContext.Key) -cne $inputSha) {
                throw 'Companion source or build context changed during the jar build.'
            }
            $paths = Get-CompanionArtifactPaths $companion $expected
            $record = Get-CompanionArtifactRecord $paths.Jar $inputSha $expected
            if ($context.Cacheable) { Write-CompanionReceipt $paths.Receipt $record }
        }
        $runJar = Copy-CompanionArtifactForRun $paths.Jar $RunDir $record
        [string]$finalCommit = & git -C $root rev-parse --verify HEAD
        $finalGitCode = $LASTEXITCODE
        $finalContext = Get-CompanionBuildContext $companion $jdk $version $offline
        if ($finalGitCode -ne 0 -or $finalCommit -cne $commit -or
                (Get-CompanionInputFingerprint $companion $finalContext.Key) -cne $inputSha) {
            throw 'Companion source or build context changed while staging the client artifact.'
        }
        $runReceipt = Join-Path $RunDir 'companion-build.json'
        if (Test-Path -LiteralPath $runReceipt) { throw 'Companion run receipt already exists.' }
        Write-CompanionReceipt $runReceipt ([ordered]@{
            schema = 1
            origin = $origin
            checkout_commit = $commit
            input_sha256 = $record.input_sha256
            jar_sha256 = $record.jar_sha256
            id = $record.id
            version = $record.version
            minecraft = $record.minecraft
            cacheable_context = $context.Cacheable
        })
        Write-Host "Verified Companion $($record.version) ($origin, SHA-256 $($record.jar_sha256))."
        return $runJar
    } finally { $lock.Dispose() }
}

$daemonFlag = if ($env:MMC_CLIENT_GRADLE_DAEMON -eq '1') { @('--daemon') } else { @('--no-daemon') }
$base = @('-classpath', $wrapper, 'org.gradle.wrapper.GradleWrapperMain') + $daemonFlag + @('--console=plain') + $offlineGradleArgs
$windowManager = $null
try {
    if ($IsLinux) { $windowManager = Start-StockWindowManager }
    $env:MODDEDMC_TESTKIT_COMPANION_JAR = Get-StockCompanionJar
    exit (Invoke-StockJava ($base + @('-p', (Join-Path $root 'client-testkit'), 'runClientGameTest')))
} finally {
    Remove-Item Env:MODDEDMC_TESTKIT_TOKEN,Env:MODDEDMC_TESTKIT_COMPANION_JAR -ErrorAction SilentlyContinue
    if ($IsLinux) { Close-StockProcess $windowManager }
}
