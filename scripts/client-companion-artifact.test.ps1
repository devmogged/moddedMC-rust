# Synthetic metadata/byte fixtures only: no Gradle, game, network or desktop.
$ErrorActionPreference = 'Stop'
. (Join-Path $PSScriptRoot 'client-companion-artifact.ps1')
Add-Type -AssemblyName System.IO.Compression.FileSystem

function Assert-That([bool]$Condition, [string]$Message) {
    if (-not $Condition) { throw $Message }
}
function Assert-Throws([scriptblock]$Action, [string]$Message) {
    $threw = $false
    try { & $Action | Out-Null } catch { $threw = $true }
    Assert-That $threw $Message
}
function Write-TestText([string]$Path, [string]$Value) {
    [void][IO.Directory]::CreateDirectory((Split-Path $Path -Parent))
    [IO.File]::WriteAllText($Path, $Value, [Text.UTF8Encoding]::new($false))
}
function Write-TestZipEntry($Zip, [string]$Name, [string]$Value) {
    $entry = $Zip.CreateEntry($Name)
    $writer = [IO.StreamWriter]::new($entry.Open(), [Text.UTF8Encoding]::new($false))
    try { $writer.Write($Value) } finally { $writer.Dispose() }
}
function New-TestCompanionJar([string]$Path, [string]$Version = '0.1.0', [string]$Content = 'class-fixture',
        [switch]$NoClass, [switch]$DuplicateMetadata, [string]$Minecraft = '26.3') {
    if (Test-Path -LiteralPath $Path) { [IO.File]::Delete($Path) }
    [void][IO.Directory]::CreateDirectory((Split-Path $Path -Parent))
    $zip = [IO.Compression.ZipFile]::Open($Path, [IO.Compression.ZipArchiveMode]::Create)
    try {
        $metadata = [ordered]@{
            id = 'moddedmc-companion'
            version = $Version
            depends = @{ minecraft = $Minecraft; fabricloader = '>=0.20.1'; java = '>=25' }
            entrypoints = @{ client = @('dev.moddedmc.companion.Companion') }
        } | ConvertTo-Json -Depth 5 -Compress
        Write-TestZipEntry $zip 'fabric.mod.json' $metadata
        if ($DuplicateMetadata) { Write-TestZipEntry $zip 'fabric.mod.json' $metadata }
        if (-not $NoClass) {
            Write-TestZipEntry $zip 'dev/moddedmc/companion/Companion.class' $Content
        }
    } finally { $zip.Dispose() }
}

# Exercise the exact Gradle arguments shared by the stock launcher and cohort preparation.
foreach ($script in @('client.ps1', 'prepare-stock-companion.ps1')) {
    $tokens = $null
    $errors = $null
    $null = [System.Management.Automation.Language.Parser]::ParseFile(
        (Join-Path $PSScriptRoot $script), [ref]$tokens, [ref]$errors)
    Assert-That ($errors.Count -eq 0) "$script must parse"
}
$wrapper = 'fixture path with spaces/gradle-wrapper.jar'
$offlineGradleArgs = @('--gradle-user-home', 'another fixture path with spaces', '--offline', '-Dorg.gradle.java.installations.auto-download=false')
$previousFlags = @{}
foreach ($name in @('MMC_CLIENT_GRADLE_DAEMON', 'MMC_CLIENT_FULL_JIT')) {
    $previousFlags[$name] = [Environment]::GetEnvironmentVariable($name, 'Process')
}
try {
    foreach ($case in @(
        @{ Daemon = $null; Full = $null; Jit = $true; Mode = '--no-daemon' },
        @{ Daemon = '0'; Full = '1'; Jit = $false; Mode = '--no-daemon' },
        @{ Daemon = '1'; Full = '0'; Jit = $false; Mode = '--daemon' },
        @{ Daemon = '1'; Full = '1'; Jit = $false; Mode = '--daemon' }
    )) {
        [Environment]::SetEnvironmentVariable('MMC_CLIENT_GRADLE_DAEMON', $case.Daemon, 'Process')
        [Environment]::SetEnvironmentVariable('MMC_CLIENT_FULL_JIT', $case.Full, 'Process')
        $observed = @(Get-StockGradleArgs $wrapper $offlineGradleArgs)
        $expectedArgs = @()
        if ($case.Jit) { $expectedArgs += '-XX:TieredStopAtLevel=1' }
        $expectedArgs += @('-classpath', $wrapper, 'org.gradle.wrapper.GradleWrapperMain', $case.Mode)
        if ($case.Jit) { $expectedArgs += @('-Dorg.gradle.jvmargs=-Xmx2G -XX:TieredStopAtLevel=1', '-Dorg.gradle.vfs.watch=false') }
        $expectedArgs += @('--console=plain') + $offlineGradleArgs
        Assert-That ($observed.Count -eq $expectedArgs.Count) 'stock Gradle argv was collapsed or gained an empty JVM flag'
        for ($i = 0; $i -lt $expectedArgs.Count; $i++) {
            Assert-That ($observed[$i] -is [string] -and $observed[$i] -ceq $expectedArgs[$i]) "wrong stock Gradle argv element $i"
        }
    }
} finally {
    foreach ($name in $previousFlags.Keys) {
        [Environment]::SetEnvironmentVariable($name, $previousFlags[$name], 'Process')
    }
}

$directory = Join-Path ([IO.Path]::GetTempPath()) ('mmc-companion-cache-test-' + [guid]::NewGuid().ToString('N'))
$project = Join-Path $directory 'companion'
$run = Join-Path $directory 'run'
$gradle = Join-Path $directory 'gradle'
$lock = $null
$environment = @{}
try {
    [void][IO.Directory]::CreateDirectory($project)
    [void][IO.Directory]::CreateDirectory($run)
    [void][IO.Directory]::CreateDirectory($gradle)
    # Isolate environment-name checks from CI's own Java options; values are
    # neither printed nor used by these synthetic tests.
    foreach ($name in [Environment]::GetEnvironmentVariables().Keys) {
        if ($name.StartsWith('ORG_GRADLE_PROJECT_', [StringComparison]::OrdinalIgnoreCase) -or
                $name -in @('JAVA_TOOL_OPTIONS', 'JDK_JAVA_OPTIONS', '_JAVA_OPTIONS', 'JAVA_OPTS', 'GRADLE_OPTS', 'GRADLE_USER_HOME',
                    'MMC_CLIENT_LINUX_NATIVES_REPO', 'MMC_CLIENT_LINUX_NATIVES_SHA256')) {
            $environment[$name] = [Environment]::GetEnvironmentVariable($name)
            Remove-Item -LiteralPath "Env:$name"
        }
    }
    $env:GRADLE_USER_HOME = $gradle
    $wrapperProperties = Join-Path $project 'gradle/wrapper/gradle-wrapper.properties'
    Write-TestText $wrapperProperties (@(
        'distributionBase=GRADLE_USER_HOME',
        'distributionPath=wrapper/dists',
        'distributionUrl=https\://downloads.gradle.org/distributions/gradle-9.9.1-bin.zip',
        'zipStoreBase=GRADLE_USER_HOME',
        'zipStorePath=wrapper/dists',
        ('distributionSha256Sum=' + ('1' * 64))
    ) -join [char]10)
    $context = Get-CompanionBuildContext $project $directory 'synthetic-java-version' $true
    Assert-That $context.Cacheable 'known test context must be cacheable'
    $env:MMC_CLIENT_LINUX_NATIVES_SHA256 = '63b0d2864f96c586761cd4fb7a48e82e6b90a76021757fb8bfbb8a8811d2565a'
    Assert-Throws { Get-CompanionBuildContext $project $directory 'synthetic-java-version' $true } 'current partial mirror pin must fail before cache'
    Remove-Item Env:MMC_CLIENT_LINUX_NATIVES_SHA256
    $versionProperties = Join-Path $project 'gradle.properties'
    Write-TestText $versionProperties 'minecraft_version=26.4.1'
    $env:MMC_CLIENT_LINUX_NATIVES_SHA256 = '755d781765e4b2ac5530494373f619fa64fef7c5e68e40f206dff2b1e8e9dc8e'
    Assert-Throws { Get-CompanionBuildContext $project $directory 'synthetic-java-version' $true } 'historical pin on current source must fail before cache'
    Remove-Item Env:MMC_CLIENT_LINUX_NATIVES_SHA256
    Remove-Item -LiteralPath $versionProperties
    Assert-That ((Get-CompanionBuildContext $project $directory 'synthetic-java-version' $true).Key -ceq $context.Key) 'no mirror preserves old context'
    if ($IsLinux) {
        $mirror = Join-Path $directory 'mirror'
        $relative = 'example/code/demo/1/demo-1.pom'
        $file = Join-Path $mirror $relative
        Write-TestText $file 'reviewed code descriptor'
        $rows = @(@{ path = $relative; bytes = (Get-Item -LiteralPath $file).Length; sha256 = Get-CompanionFileHash $file })
        Test-CompanionRuntimeMirrorFiles $mirror $rows
        Assert-Throws { Test-CompanionRuntimeMirrorFiles ($mirror + '/') $rows } 'noncanonical mirror must fail'
        Write-TestText $file 'changed! code descriptor'
        Assert-Throws { Test-CompanionRuntimeMirrorFiles $mirror $rows } 'changed current mirror file must fail'
        Write-TestText $file 'reviewed code descriptor'
        Write-TestText (Join-Path $mirror 'extra.jar') 'unreviewed'
        Assert-Throws { Test-CompanionRuntimeMirrorFiles $mirror $rows } 'extra file must fail'
        Remove-Item -LiteralPath (Join-Path $mirror 'extra.jar')
        Remove-Item -LiteralPath $file
        New-Item -ItemType SymbolicLink -Path $file -Target $wrapperProperties | Out-Null
        Assert-Throws { Test-CompanionRuntimeMirrorFiles $mirror $rows } 'linked mirror file must fail'
        Remove-Item -LiteralPath $file
        Assert-Throws { Test-CompanionRuntimeMirrorFiles $mirror $rows } 'missing mirror file must fail'
    }
    $warningMemory = "[0.001s][warning][os,container] Cgroup memory controller path at '/sys/fs/cgroup' seems to have moved to '/synthetic-test', detected limits won't be accurate"
    $warningCpu = $warningMemory.Replace('memory controller', 'cpu controller')
    $versionText = @($warningMemory, $warningCpu, 'openjdk version "25.0.5" LTS',
        'OpenJDK Runtime Environment Temurin-25.0.5+8', 'OpenJDK 64-Bit Server VM mixed mode') -join [char]10
    $timed = Get-CompanionBuildContext $project $directory $versionText $true
    $shifted = Get-CompanionBuildContext $project $directory ($versionText.Replace('[0.001s]', '[0.017s]')) $true
    Assert-That ($timed.Cacheable -and $timed.Key -ceq $shifted.Key) 'volatile container timing alone must preserve identity'
    foreach ($different in @(
            $versionText.Replace('/synthetic-test', '/different'),
            $versionText.Replace('memory controller', 'other controller'),
            $versionText.Replace('25.0.5', '25.0.6'),
            $versionText.Replace('Temurin', 'DifferentVM'),
            $versionText.Replace('mixed mode', 'interpreted mode'),
            $versionText.Replace("won't be accurate", 'changed diagnostic'),
            ($versionText + [char]10 + '[0.001s][warning][different] other warning')
    )) {
        Assert-That ((Get-CompanionBuildContext $project $directory $different $true).Key -cne $timed.Key) 'changed JVM identity or diagnostic must invalidate reuse'
    }
    Assert-That ($context.Key -cne $timed.Key) 'missing warning must remain a different context'
    Write-TestText (Join-Path $gradle 'gradle.properties') 'synthetic override'
    $overridden = Get-CompanionBuildContext $project $directory 'synthetic-java-version' $true
    Assert-That (-not $overridden.Cacheable) 'external Gradle properties must disable reuse'
    [IO.File]::Delete((Join-Path $gradle 'gradle.properties'))
    $env:ORG_GRADLE_PROJECT_version = 'synthetic-override'
    Assert-That (-not (Get-CompanionBuildContext $project $directory 'synthetic-java-version' $true).Cacheable) 'environment property override must disable reuse'
    Remove-Item Env:ORG_GRADLE_PROJECT_version
    $distributionInit = Join-Path $gradle 'wrapper/dists/gradle-9.9.1-bin/hash/gradle-9.9.1/init.d'
    Write-TestText (Join-Path $distributionInit 'readme.txt') 'stock README fixture'
    Assert-That (Get-CompanionBuildContext $project $directory 'synthetic-java-version' $true).Cacheable 'stock distribution README must not disable reuse'
    Write-TestText (Join-Path $distributionInit 'custom.gradle.kts') 'synthetic distribution init script'
    Assert-That (-not (Get-CompanionBuildContext $project $directory 'synthetic-java-version' $true).Cacheable) 'distribution init script must disable reuse'
    [IO.File]::Delete((Join-Path $distributionInit 'custom.gradle.kts'))
    $originalWrapperProperties = [IO.File]::ReadAllText($wrapperProperties)
    Write-TestText $wrapperProperties ($originalWrapperProperties.Replace('downloads.gradle.org', 'example.invalid'))
    Assert-That (-not (Get-CompanionBuildContext $project $directory 'synthetic-java-version' $true).Cacheable) 'unmodeled distribution URL must disable reuse'
    Write-TestText $wrapperProperties $originalWrapperProperties

    $props = Join-Path $project 'gradle.properties'
    Write-TestText $props (@('version=0.1.0','minecraft_version=26.3','loader_version=0.20.1') -join [char]10)
    Write-TestText (Join-Path $project 'build.gradle') 'synthetic build'
    Write-TestText (Join-Path $project 'settings.gradle') 'synthetic settings'
    $wrapper = Join-Path $project 'gradle/wrapper/gradle-wrapper.jar'
    Write-TestText $wrapper 'wrapper bytes'
    $source = Join-Path $project 'src/main/java/Foo.java'
    Write-TestText $source 'source bytes'
    $metadataPath = Join-Path $project 'src/main/resources/fabric.mod.json'
    Write-TestText $metadataPath (([ordered]@{
        id = 'moddedmc-companion'
        version = ('$' + '{version}')
        depends = @{ minecraft = '26.3'; fabricloader = '>=0.20.1'; java = '>=25' }
        entrypoints = @{ client = @('dev.moddedmc.companion.Companion') }
    }) | ConvertTo-Json -Depth 5 -Compress)
    $expected = Get-CompanionExpectedMetadata $project
    Assert-That ($expected.version -ceq '0.1.0' -and $expected.minecraft -ceq '26.3') 'expected source metadata'
    $originalMetadata = [IO.File]::ReadAllText($metadataPath)
    Write-TestText $metadataPath ($originalMetadata.Replace('26.3', '26.4'))
    Assert-Throws { Get-CompanionExpectedMetadata $project } 'source metadata and build Minecraft property must agree'
    Write-TestText $metadataPath $originalMetadata
    $sha = Get-CompanionInputFingerprint $project $context.Key
    Assert-That ($sha -ceq (Get-CompanionInputFingerprint $project $context.Key)) 'stable fingerprint'
    [IO.File]::SetLastWriteTimeUtc($source, [datetime]'2000-01-01T00:00:00Z')
    Assert-That ($sha -ceq (Get-CompanionInputFingerprint $project $context.Key)) 'mtime-only change should not invalidate a content fingerprint'
    Write-TestText $source 'different bytes with old timestamp'
    [IO.File]::SetLastWriteTimeUtc($source, [datetime]'2000-01-01T00:00:00Z')
    Assert-That ($sha -cne (Get-CompanionInputFingerprint $project $context.Key)) 'old-timestamp changed source must invalidate'
    Write-TestText $source 'source bytes'
    [IO.File]::Delete($source)
    Assert-That ($sha -cne (Get-CompanionInputFingerprint $project $context.Key)) 'deleted source must invalidate'
    Write-TestText $source 'source bytes'
    Write-TestText $wrapper 'changed wrapper bytes'
    Assert-That ($sha -cne (Get-CompanionInputFingerprint $project $context.Key)) 'wrapper bytes must invalidate'
    Write-TestText $wrapper 'wrapper bytes'
    Write-TestText $wrapperProperties ($originalWrapperProperties + [char]10 + 'networkTimeout=5000')
    Assert-That ($sha -cne (Get-CompanionInputFingerprint $project $context.Key)) 'wrapper configuration must invalidate even when version unchanged'
    Write-TestText $wrapperProperties $originalWrapperProperties
    $extra = Join-Path $project 'buildSrc/config.gradle'
    Write-TestText $extra 'untracked build configuration'
    Assert-That ($sha -cne (Get-CompanionInputFingerprint $project $context.Key)) 'additional build config must invalidate'
    [IO.File]::Delete($extra)
    [IO.Directory]::Delete((Split-Path $extra -Parent))
    Assert-That ($sha -ceq (Get-CompanionInputFingerprint $project $context.Key)) 'reverting bytes/paths should recover fingerprint'

    $lock = Enter-CompanionArtifactLock $project 100
    $wait = [Diagnostics.Stopwatch]::StartNew()
    $contention = $null
    try {
        $contender = Enter-CompanionArtifactLock $project 150
        $contender.Dispose()
    } catch { $contention = $_.Exception.Message }
    Assert-That ($contention -like '*Timed out waiting for the shared Companion build*' -and $wait.ElapsedMilliseconds -ge 100) 'same-checkout second build must report bounded contention, not enter the held lock'
    $paths = Get-CompanionArtifactPaths $project $expected
    New-TestCompanionJar $paths.Jar
    Assert-That ($sha -ceq (Get-CompanionInputFingerprint $project $context.Key)) 'generated build output must not fingerprint itself'
    Assert-That ($null -eq (Get-VerifiedCompanionReceipt $paths $sha $expected $true)) 'receipt missing: rebuild'
    $record = Get-CompanionArtifactRecord $paths.Jar $sha $expected
    Write-CompanionReceipt $paths.Receipt $record
    Assert-That ($record.jar_sha256 -ceq (Get-VerifiedCompanionReceipt $paths $sha $expected $true).jar_sha256) 'verified local artifact must hit'
    Assert-That ($null -eq (Get-VerifiedCompanionReceipt $paths $sha $expected $true -ForceRebuild)) 'force rebuild must miss'
    Assert-That ($null -eq (Get-VerifiedCompanionReceipt $paths $sha $expected $false)) 'unmodeled external context must miss'
    Assert-That ($null -eq (Get-VerifiedCompanionReceipt $paths ('0' * 64) $expected $true)) 'wrong input SHA must miss'
    Write-TestText $paths.Receipt 'not a JSON receipt'
    Assert-That ($null -eq (Get-VerifiedCompanionReceipt $paths $sha $expected $true)) 'malformed receipt must miss'
    Write-CompanionReceipt $paths.Receipt $record

    $staged = Copy-CompanionArtifactForRun $paths.Jar $run $record
    New-TestCompanionJar $paths.Jar -Content 'different class bytes'
    Assert-That ($null -eq (Get-VerifiedCompanionReceipt $paths $sha $expected $true)) 'same metadata but replaced JAR must miss'
    Assert-That ((Get-CompanionFileHash $staged) -ceq $record.jar_sha256) 'staged artifact must retain verified original bytes'
    Assert-Throws { Copy-CompanionArtifactForRun $paths.Jar $run $record } 'staged file must not be overwritten'
    $freshRecord = Get-CompanionArtifactRecord $paths.Jar $sha $expected
    Write-CompanionReceipt $paths.Receipt $freshRecord
    Assert-That ($freshRecord.jar_sha256 -ceq (Get-VerifiedCompanionReceipt $paths $sha $expected $true).jar_sha256) 'atomic receipt replacement must identify new artifact'
    $build = {
        param($Tasks)
        Assert-That (($Tasks -join '|') -ceq "--rerun-tasks|--no-build-cache|-p|$project|jar") 'unexpected build arguments'
        New-TestCompanionJar $paths.Jar -Content 'a new offline build'
        return 0
    }
    [IO.File]::Delete($paths.Jar)
    $prepared = Get-StockCompanionBuild $project $directory 'synthetic-java-version' $true $build
    Assert-That ($prepared.Origin -ceq 'gradle-build' -and $prepared.Record.jar_sha256 -cne $freshRecord.jar_sha256) 'prepare must pin the new bytes'
    $noBuild = { throw 'unexpected second build' }
    $verified = Get-StockCompanionBuild $project $directory 'synthetic-java-version' $true $noBuild $prepared.Record.jar_sha256
    Assert-That ($verified.Origin -ceq 'local-cache') 'the actual launcher must reuse a valid prepared jar'
    Assert-Throws {
        Get-StockCompanionBuild $project $directory 'synthetic-java-version' $true $noBuild $freshRecord.jar_sha256
    } 'an older plan must fail before a game starts'
    Write-TestText $source 'changed after the plan'
    Assert-Throws {
        Get-StockCompanionBuild $project $directory 'synthetic-java-version' $true {
            Write-TestText $source 'changed again during the build'
            return 0
        }
    } 'a changing source must invalidate the build'
    Write-TestText $source 'source bytes'
    New-TestCompanionJar $paths.Jar -Version '0.1.1'
    Assert-Throws { Get-CompanionArtifactRecord $paths.Jar $sha $expected } 'wrong generated version must fail'
    New-TestCompanionJar $paths.Jar -Minecraft '26.4'
    Assert-Throws { Get-CompanionArtifactRecord $paths.Jar $sha $expected } 'wrong Minecraft version must fail'
    New-TestCompanionJar $paths.Jar -NoClass
    Assert-Throws { Get-CompanionArtifactRecord $paths.Jar $sha $expected } 'entrypoint class absent must fail'
    New-TestCompanionJar $paths.Jar -DuplicateMetadata
    Assert-Throws { Get-CompanionArtifactRecord $paths.Jar $sha $expected } 'ambiguous Fabric metadata must fail'
    Write-TestText $paths.Jar 'not a ZIP'
    Assert-That ($null -eq (Get-VerifiedCompanionReceipt $paths $sha $expected $true)) 'unreadable archive must miss'

    $lock.Dispose()
    $lock = Enter-CompanionArtifactLock $project 100
    $lock.Dispose()
    $lock = $null
    if ($IsLinux) {
        $link = Join-Path $project 'src/linked.java'
        New-Item -ItemType SymbolicLink -Path $link -Target $source | Out-Null
        Assert-Throws { Get-CompanionInputFingerprint $project $context.Key } 'linked input must fail, not be traversed'
        Remove-Item -LiteralPath $link
    }
    Write-Host 'Companion artifact freshness synthetic checks passed.'
} finally {
    if ($lock) { $lock.Dispose() }
    Remove-Item Env:GRADLE_USER_HOME,Env:ORG_GRADLE_PROJECT_version,Env:MMC_CLIENT_LINUX_NATIVES_REPO,Env:MMC_CLIENT_LINUX_NATIVES_SHA256 -ErrorAction SilentlyContinue
    foreach ($name in $environment.Keys) {
        [Environment]::SetEnvironmentVariable($name, $environment[$name])
    }
    if (Test-Path -LiteralPath $directory) { Remove-Item -LiteralPath $directory -Recurse -Force }
}

& (Join-Path $PSScriptRoot 'client-bundle.test.ps1')
