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

# A separately owned tiny ZIP with explicit metadata size, never a real mod JAR.
function New-TestSizedCompanionJar([string]$Path, [string]$Metadata) {
    if (Test-Path -LiteralPath $Path) { [IO.File]::Delete($Path) }
    $zip = [IO.Compression.ZipFile]::Open($Path, [IO.Compression.ZipArchiveMode]::Create)
    try {
        $entry = $zip.CreateEntry('fabric.mod.json', [IO.Compression.CompressionLevel]::NoCompression)
        $writer = [IO.StreamWriter]::new($entry.Open(), [Text.UTF8Encoding]::new($false))
        try { $writer.Write($Metadata) } finally { $writer.Dispose() }
        Write-TestZipEntry $zip 'dev/moddedmc/companion/Companion.class' 'class-fixture'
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
# Check the real shared lock call and keep its existing open mode, without
# executing the producer or opening any real checkout's lock.
$lockTokens = $null; $lockParseErrors = $null
$lockAst = [System.Management.Automation.Language.Parser]::ParseFile(
    (Join-Path $PSScriptRoot 'client-companion-artifact.ps1'), [ref]$lockTokens, [ref]$lockParseErrors)
Assert-That ($lockParseErrors.Count -eq 0) 'Companion artifact helper must parse'
$lockFunctions = @($lockAst.FindAll({
    param($node)
    $node -is [System.Management.Automation.Language.FunctionDefinitionAst] -and
        $node.Name -ceq 'Enter-CompanionArtifactLock'
}, $true))
Assert-That ($lockFunctions.Count -eq 1) 'Expected exactly one Companion lock helper'
$lockGuards = @($lockFunctions[0].Body.FindAll({
    param($node)
    $node -is [System.Management.Automation.Language.CommandAst] -and
        $node.GetCommandName() -ceq 'Assert-CompanionPlainItem' -and
        $node.CommandElements.Count -ge 2 -and $node.CommandElements[1].Extent.Text -ceq '$lock'
}, $true))
$lockOpens = @($lockFunctions[0].Body.FindAll({
    param($node)
    $node -is [System.Management.Automation.Language.InvokeMemberExpressionAst] -and
        $node.Expression.Extent.Text -ceq '[IO.File]' -and $node.Member.Extent.Text -ceq 'Open' -and
        $node.Arguments.Count -ge 1 -and $node.Arguments[0].Extent.Text -ceq '$lock'
}, $true))
Assert-That ($lockGuards.Count -eq 1 -and $lockOpens.Count -eq 1) 'Expected unique raw lock check and open'
$guardArgs = @($lockGuards[0].CommandElements | ForEach-Object { $_.Extent.Text }) -join '|'
Assert-That ($guardArgs -ceq 'Assert-CompanionPlainItem|$lock|$false|-Optional|-ExclusiveArtifact') 'Raw lock must have optional exclusive custody'
$openArgs = @($lockOpens[0].Arguments | ForEach-Object { $_.Extent.Text }) -join '|'
Assert-That ($openArgs -ceq '$lock|[IO.FileMode]::OpenOrCreate|[IO.FileAccess]::ReadWrite|[IO.FileShare]::None') 'Shared lock open semantics changed'
Assert-That ($lockGuards[0].Extent.EndOffset -lt $lockOpens[0].Extent.StartOffset) 'Shared lock open precedes custody check'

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
                            'MMC_CLIENT_PF_EMI_REPO', 'MMC_CLIENT_PF_EMI_SHA256', 'MMC_CLIENT_MINECRAFT_METADATA_SHA256')) {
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
    Assert-That ($null -eq $context.PfEmiMirror) 'ordinary context must not opt into PF-EMI repair'
    Assert-That ($null -eq $context.OriginalMinecraftMetadata) 'ordinary context must not opt into original metadata'
    if ($IsLinux -and ([Runtime.InteropServices.RuntimeInformation]::OSArchitecture).ToString() -ceq 'X64') {
        $mirror = Join-Path $directory 'pf-emi-mirror'
        $leaf = Join-Path $mirror 'maven/modrinth/pf-emi/GMv7pih4'
        $fixtureJar = Join-Path $leaf 'pf-emi-GMv7pih4.jar'
        $fixturePom = Join-Path $leaf 'pf-emi-GMv7pih4.pom'
        Write-TestText $fixtureJar 'synthetic jar bytes'
        Write-TestText $fixturePom 'synthetic pom bytes'
        $fixturePins = @(@($fixtureJar, $fixturePom) | ForEach-Object {
            $item = Get-Item -LiteralPath $_
            [pscustomobject]@{ Name = $item.Name; Size = $item.Length; Sha256 = (Get-CompanionFileHash $_) }
        })
        Assert-CompanionLocalMavenPair $mirror $fixturePins
        $extra = Join-Path $leaf 'unreviewed.jar'
        Write-TestText $extra 'not admitted'
        Assert-Throws { Assert-CompanionLocalMavenPair $mirror $fixturePins } 'extra local artifact must fail'
        Remove-Item -LiteralPath $extra
        Write-TestText $fixtureJar 'synthetic BAD bytes'
        Assert-Throws { Assert-CompanionLocalMavenPair $mirror $fixturePins } 'changed pinned bytes must fail'
        Write-TestText $fixtureJar 'synthetic jar bytes'
        Assert-CompanionLocalMavenPair $mirror $fixturePins
        $other = Join-Path $directory 'linked-fixture.jar'
        Write-TestText $other 'synthetic jar bytes'
        Remove-Item -LiteralPath $fixtureJar
        New-Item -ItemType SymbolicLink -Path $fixtureJar -Target $other | Out-Null
        Assert-Throws { Assert-CompanionLocalMavenPair $mirror $fixturePins } 'linked local artifact must fail'
        Remove-Item -LiteralPath $fixtureJar
        Write-TestText $fixtureJar 'synthetic jar bytes'
        $mirrorProject = Join-Path $directory 'mirror-project'
        Write-TestText (Join-Path $mirrorProject 'gradle.properties') 'minecraft_version=26.4.1'
        $env:MMC_CLIENT_PF_EMI_REPO = $mirror
        Assert-Throws { Get-CompanionPfEmiMirrorContext $mirrorProject $true } 'missing PF-EMI manifest pin must fail'
        $env:MMC_CLIENT_PF_EMI_SHA256 = '5988a0eda799d8eb1f20830c8e941572942ad5af7928ce976ec42c731fe8d0d3'
        Assert-Throws { Get-CompanionPfEmiMirrorContext $mirrorProject $false } 'online launcher cannot select the mirror'
        Assert-Throws { Get-CompanionPfEmiMirrorContext $mirrorProject $true } 'synthetic files cannot satisfy actual released pins'
        # Mock only the fixed release-file verifier to exercise the clean
        # context gate, without shipping actual release JAR bytes in tests.
        $originalPair = ${function:Assert-CompanionLocalMavenPair}
        $mirrorWrapper = Join-Path $mirrorProject 'gradle/wrapper/gradle-wrapper.properties'
        Write-TestText $mirrorWrapper ([IO.File]::ReadAllText($wrapperProperties))
        $ambientProps = Join-Path $gradle 'gradle.properties'
        try {
            Set-Item -Path Function:Assert-CompanionLocalMavenPair -Value {
                param([string]$Root, [object[]]$Pins)
                Assert-That ($Root -ceq $mirror -and $Pins.Count -eq 2) 'fixture must exercise the actual fixed mirror context'
            }
            $mirrored = Get-CompanionBuildContext $mirrorProject $directory 'synthetic-java-version' $true
            Assert-That ($mirrored.Cacheable -and $mirrored.PfEmiMirror.sha256 -ceq '5988a0eda799d8eb1f20830c8e941572942ad5af7928ce976ec42c731fe8d0d3') 'clean explicit context must be cacheable'
            Write-TestText $ambientProps 'synthetic override'
            $failure = $null
            try { $null = Get-CompanionBuildContext $mirrorProject $directory 'synthetic-java-version' $true }
            catch { $failure = $_.Exception.Message }
            Assert-That ($failure -ceq 'PF-EMI mirror requires the clean pinned Companion Gradle/JDK context.') 'noncacheable explicit mirror must refuse before any build'
            Remove-Item -LiteralPath $ambientProps
            $env:ORG_GRADLE_PROJECT_version = 'synthetic-override'
            $failure = $null
            try { $null = Get-CompanionBuildContext $mirrorProject $directory 'synthetic-java-version' $true }
            catch { $failure = $_.Exception.Message }
            Assert-That ($failure -ceq 'PF-EMI mirror requires the clean pinned Companion Gradle/JDK context.') 'ambient project override must refuse explicit mirror'
            Remove-Item Env:ORG_GRADLE_PROJECT_version
        } finally {
            Set-Item -Path Function:Assert-CompanionLocalMavenPair -Value $originalPair
            if (Test-Path -LiteralPath $ambientProps) { Remove-Item -LiteralPath $ambientProps }
            Remove-Item Env:ORG_GRADLE_PROJECT_version -ErrorAction SilentlyContinue
        }
        Remove-Item Env:MMC_CLIENT_PF_EMI_REPO,Env:MMC_CLIENT_PF_EMI_SHA256
        Assert-That ((Get-CompanionBuildContext $mirrorProject $directory 'synthetic-java-version' $true).Key -cne $mirrored.Key) 'ordinary and mirror contexts must have distinct keys'

        $metadataPin = '357e97fcea9159ae972397c8dcc6936b54725a203f9058f92cff145f87b4fcf2'
        $ordinaryMetadata = Get-CompanionBuildContext $mirrorProject $directory 'synthetic-java-version' $true
        $env:MMC_CLIENT_MINECRAFT_METADATA_SHA256 = '0' * 64
        Assert-Throws { Get-CompanionMinecraftMetadataContext $mirrorProject $gradle $true } 'wrong original metadata pin must fail'
        $env:MMC_CLIENT_MINECRAFT_METADATA_SHA256 = $metadataPin
        Assert-Throws { Get-CompanionMinecraftMetadataContext $mirrorProject $gradle $false } 'online ordinary launcher must refuse explicit original metadata context'
        Assert-Throws { Get-CompanionMinecraftMetadataContext $mirrorProject $gradle $true } 'missing original JSON must fail'
        $metadata = Join-Path $gradle 'caches/fabric-loom/26.4.1/minecraft_info_c4676b62.json'
        Write-TestText $metadata ('x' * 47944)
        Assert-Throws { Get-CompanionMinecraftMetadataContext $mirrorProject $gradle $true } 'same-size synthetic JSON cannot satisfy actual released metadata pin'
        $originalMetadataHash = ${function:Get-CompanionFileHash}
        try {
            # Mock only the actual fixed-file digest, not path/size/version,
            # clean-context gate or fingerprint construction.
            Set-Item -Path Function:Get-CompanionFileHash -Value {
                param([string]$Path, [string]$Algorithm = 'SHA256')
                Assert-That ($Path -ceq $metadata) 'exact canonical custom Loom cache leaf required'
                if ($Algorithm -ceq 'SHA1') { return '2e78ccd27d8b41f8450ba452a9d47689ee544578' }
                Assert-That ($Algorithm -ceq 'SHA256') 'only the exact original metadata digests are expected'
                return $metadataPin
            }
            $metadataContext = Get-CompanionBuildContext $mirrorProject $directory 'synthetic-java-version' $true
            Assert-That ($metadataContext.Cacheable -and $metadataContext.OriginalMinecraftMetadata.sha256 -ceq $metadataPin) 'explicit original metadata context must be bound'
            Assert-That ($metadataContext.Key -cne $ordinaryMetadata.Key) 'opt-in and default metadata must have distinct Companion identities'
            $env:ORG_GRADLE_PROJECT_version = 'synthetic-override'
            Assert-Throws { Get-CompanionBuildContext $mirrorProject $directory 'synthetic-java-version' $true } 'ambient project override must refuse explicit metadata'
            Remove-Item Env:ORG_GRADLE_PROJECT_version
        } finally {
            Set-Item -Path Function:Get-CompanionFileHash -Value $originalMetadataHash
            Remove-Item Env:MMC_CLIENT_MINECRAFT_METADATA_SHA256,Env:ORG_GRADLE_PROJECT_version -ErrorAction SilentlyContinue
        }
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
    if ($PSVersionTable.PSEdition -ceq 'Core' -and -not $IsWindows) {
        $linkCommand = (Get-Command ln -CommandType Application -ErrorAction Stop | Select-Object -First 1).Source
        $expectedFailure = 'Companion Unix artifact must be a regular file with exactly one link.'
        $buildCalls = [Collections.Generic.List[string]]::new()
        $verifiedInput = $prepared.Record.input_sha256
        Assert-That ($null -ne (Get-VerifiedCompanionReceipt $paths $verifiedInput $expected $true)) 'The direct owned cache control must qualify before alias tests.'
        $forbiddenBuild = { $buildCalls.Add('build'); return 0 }
        foreach ($kind in @('jar','receipt')) {
            $artifactPath = if ($kind -ceq 'jar') { $paths.Jar } else { $paths.Receipt }
            $alias = Join-Path $directory "hard-$kind"
            $hash = Get-CompanionFileHash $artifactPath
            & $linkCommand $artifactPath $alias
            Assert-That ($LASTEXITCODE -eq 0) "Could not create the owned $kind hardlink fixture."
            try {
                $stat = (Get-Item -LiteralPath $alias -Force).UnixStat
                Assert-That ([string]$stat.ItemType -ceq 'File' -and $stat.HardlinkCount -eq 2) "Not an actual $kind hardlink fixture."
                foreach ($raw in @($artifactPath,$alias)) {
                    # Unflagged source/toolchain checks retain their prior behavior.
                    Assert-CompanionPlainItem $raw $false
                    $failure = $null
                    try { Assert-CompanionPlainItem $raw $false -ExclusiveArtifact }
                    catch { $failure = $_.Exception.Message }
                    Assert-That ($failure -ceq $expectedFailure) "Hardlinked $kind name passed custody."
                }
                $failure = $null
                try {
                    $null = Get-StockCompanionBuild $project $directory 'synthetic-java-version' $true $forbiddenBuild
                } catch { $failure = $_.Exception.Message }
                Assert-That ($failure -ceq $expectedFailure -and $buildCalls.Count -eq 0) "Hardlinked $kind was accepted or requested a build."
                Assert-That ($null -eq (Get-VerifiedCompanionReceipt $paths $verifiedInput $expected $true)) "Hardlinked $kind was accepted by direct cache verification."
                if ($kind -ceq 'jar') {
                    $failure = $null
                    try { $null = Get-CompanionArtifactRecord $paths.Jar $verifiedInput $expected }
                    catch { $failure = $_.Exception.Message }
                    Assert-That ($failure -ceq $expectedFailure) 'Hardlinked JAR passed direct artifact verification.'
                    $blockedRun = Join-Path $directory 'blocked-hard-jar-run'
                    [void][IO.Directory]::CreateDirectory($blockedRun)
                    $failure = $null
                    try { $null = Copy-CompanionArtifactForRun $paths.Jar $blockedRun $prepared.Record }
                    catch { $failure = $_.Exception.Message }
                    Assert-That ($failure -ceq $expectedFailure) 'Hardlinked JAR passed staging.'
                    Assert-That (@(Get-ChildItem -LiteralPath $blockedRun -Force).Count -eq 0) 'Hardlinked JAR staged an artifact.'
                }
                Assert-That ((Get-CompanionFileHash $artifactPath) -ceq $hash -and
                    (Get-CompanionFileHash $alias) -ceq $hash) "Hardlinked $kind refusal changed bytes."
            } finally { [IO.File]::Delete($alias) }
        }
        # Metadata-only FIFO probes. Never call a read/build path on these objects.
        if ($IsLinux) {
            $fifoCommand = (Get-Command mkfifo -CommandType Application -ErrorAction Stop | Select-Object -First 1).Source
            foreach ($kind in @('jar','receipt')) {
                $artifactPath = if ($kind -ceq 'jar') { $paths.Jar } else { $paths.Receipt }
                $backup = Join-Path $directory "regular-$kind"
                [IO.File]::Move($artifactPath, $backup)
                try {
                    & $fifoCommand $artifactPath
                    Assert-That ($LASTEXITCODE -eq 0) "Could not create the owned $kind FIFO fixture."
                    $fifoStat = (Get-Item -LiteralPath $artifactPath -Force).UnixStat
                    Assert-That ([string]$fifoStat.ItemType -ceq 'NamedPipe') "Not an actual $kind FIFO fixture."
                    $failure = $null
                    try { $null = Get-CompanionArtifactPaths $project $expected }
                    catch { $failure = $_.Exception.Message }
                    Assert-That ($failure -ceq $expectedFailure) "Special $kind reached the pre-build path."
                } finally {
                    [IO.File]::Delete($artifactPath)
                    [IO.File]::Move($backup, $artifactPath)
                }
            }
        }
        $verified = Get-StockCompanionBuild $project $directory 'synthetic-java-version' $true $noBuild $prepared.Record.jar_sha256
        Assert-That ($verified.Origin -ceq 'local-cache') 'Removing aliases or restoring ordinary files must preserve the valid cache.'
    }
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

    # Actual bytes are bounded, independently of the directory's Length.
    $overflow = [IO.MemoryStream]::new([byte[]]::new(128KB + 64))
    try {
        $failure = $null
        try { $null = Read-CompanionZipMetadata $overflow } catch { $failure = $_.Exception.Message }
        Assert-That ($failure -ceq 'Companion Fabric metadata expands beyond 128 KiB.' -and
            $overflow.Position -eq (128KB + 1)) 'Expanded metadata must refuse after at most cap plus one byte'
    } finally { $overflow.Dispose() }

    $bomText = '{"label":"' + [char]0x00e9 + '"}'
    foreach ($encoding in @([Text.UTF8Encoding]::new($true), [Text.UnicodeEncoding]::new($false, $true))) {
        [byte[]]$bomBytes = $encoding.GetPreamble() + $encoding.GetBytes($bomText)
        $bomStream = [IO.MemoryStream]::new($bomBytes)
        try { Assert-That ((Read-CompanionZipMetadata $bomStream) -ceq $bomText) 'Metadata BOM decoding changed' }
        finally { $bomStream.Dispose() }
    }

    $boundedJar = Join-Path $directory 'bounded-companion.jar'
    $boundedMetadata = [ordered]@{
        id = $expected.id
        version = $expected.version
        depends = @{ minecraft = $expected.minecraft; fabricloader = $expected.loader; java = $expected.java }
        entrypoints = @{ client = @('dev.moddedmc.companion.Companion') }
    } | ConvertTo-Json -Depth 5 -Compress
    $padding = 128KB - [Text.Encoding]::UTF8.GetByteCount($boundedMetadata)
    $exactMetadata = $boundedMetadata + (' ' * $padding)
    New-TestSizedCompanionJar $boundedJar $exactMetadata
    Assert-That ((Get-CompanionArtifactRecord $boundedJar $sha $expected).jar_sha256 -ceq
        (Get-CompanionFileHash $boundedJar)) 'Exactly 128 KiB of valid Fabric metadata must qualify'
    New-TestSizedCompanionJar $boundedJar ($exactMetadata + ' ')
    Assert-Throws { Get-CompanionArtifactRecord $boundedJar $sha $expected } 'Advertised metadata over the existing cap must fail'

    # .NET 8+ ZipArchive emits a stored entry for NoCompression. Model a
    # directory length mismatch in this small owned synthetic ZIP only.
    if ($PSVersionTable.PSEdition -ceq 'Core' -and [Environment]::Version.Major -ge 8) {
        $raw = [IO.File]::ReadAllBytes($boundedJar)
        $end = $raw.Length - 22 # this test creates no ZIP comment or ZIP64 fields
        Assert-That ([BitConverter]::IsLittleEndian -and
            [BitConverter]::ToUInt32($raw, $end) -eq 0x06054b50) 'Expected synthetic ZIP end record'
        $central = [BitConverter]::ToInt32($raw, $end + 16)
        Assert-That ([BitConverter]::ToUInt32($raw, $central) -eq 0x02014b50 -and
            [BitConverter]::ToUInt16($raw, $central + 10) -eq 0 -and
            [Text.Encoding]::UTF8.GetString($raw, $central + 46, [BitConverter]::ToUInt16($raw, $central + 28)) -ceq 'fabric.mod.json' -and
            [BitConverter]::ToUInt32($raw, $central + 20) -eq (128KB + 1) -and
            [BitConverter]::ToUInt32($raw, $central + 24) -eq (128KB + 1)) 'Expected exact stored synthetic metadata entry'
        [Array]::Copy([BitConverter]::GetBytes([uint32]1), 0, $raw, $central + 24, 4)
        [IO.File]::WriteAllBytes($boundedJar, $raw)
        $zip = [IO.Compression.ZipFile]::OpenRead($boundedJar)
        try {
            $entry = $zip.GetEntry('fabric.mod.json')
            Assert-That ($entry.Length -eq 1 -and $entry.CompressedLength -eq (128KB + 1)) 'Expected a declared-length mismatch'
        } finally { $zip.Dispose() }
        $failure = $null
        try { $null = Get-CompanionArtifactRecord $boundedJar $sha $expected }
        catch { $failure = $_.Exception.Message }
        Assert-That ($failure -ceq 'Companion Fabric metadata expands beyond 128 KiB.') 'Misleading declared metadata size must fail the actual read cap'
    } else {
        Write-Host 'Stored central-size mismatch control requires .NET 8+; bounded stream and BOM controls still ran.'
    }
    # The existing PowerShell -cne comparisons on collection-left values can
    # yield an empty (false) result; our pinned source uses exact scalar strings.
    $typedJar = Join-Path $directory 'typed-companion.jar'
    New-TestSizedCompanionJar $typedJar $boundedMetadata
    Assert-That ((Get-CompanionArtifactRecord $typedJar $sha $expected).jar_sha256 -ceq
        (Get-CompanionFileHash $typedJar)) 'Exact scalar Fabric metadata must qualify'
    foreach ($field in @('id', 'version', 'minecraft', 'fabricloader', 'java')) {
        foreach ($shape in @('matching-array', 'empty-array')) {
            $wrong = $boundedMetadata | ConvertFrom-Json
            $target = if ($field -cin @('id','version')) { $wrong } else { $wrong.depends }
            $value = $target.$field
            Assert-That ($value -is [string]) "Expected original scalar metadata for $field"
            if ($shape -ceq 'matching-array') { $target.$field = @($value) }
            else { $target.$field = @() }
            $json = $wrong | ConvertTo-Json -Depth 5 -Compress
            # Witness the actual JSON reader retains the nested array and the
            # old comparator returns false, not a mismatching scalar.
            $roundtrip = $json | ConvertFrom-Json
            $parsed = if ($field -cin @('id','version')) { $roundtrip } else { $roundtrip.depends }
            $expectedCount = if ($shape -ceq 'matching-array') { 1 } else { 0 }
            Assert-That ($parsed.$field -is [array] -and $parsed.$field.Count -eq $expectedCount -and
                -not [bool]($parsed.$field -cne $value)) "Expected formerly admitted collection field $field $shape"
            New-TestSizedCompanionJar $typedJar $json
            $failure = $null
            try { $null = Get-CompanionArtifactRecord $typedJar $sha $expected }
            catch { $failure = $_.Exception.Message }
            Assert-That ($failure -ceq 'Companion JAR generated metadata does not match its source/version.') "Non-string metadata accepted: $field $shape"
        }
    }
    Write-TestText $paths.Jar 'not a ZIP'
    Assert-That ($null -eq (Get-VerifiedCompanionReceipt $paths $sha $expected $true)) 'unreadable archive must miss'

    $lock.Dispose()
    $lock = Enter-CompanionArtifactLock $project 100
    $lock.Dispose()
    $lock = $null
    if ($PSVersionTable.PSEdition -ceq 'Core' -and -not $IsWindows) {
        $lockPath = Join-Path $project 'build/.moddedmc-client-jar.lock'
        $lockAlias = Join-Path $directory 'hard-shared.lock'
        $lockHash = Get-CompanionFileHash $lockPath
        $linkCommand = (Get-Command ln -CommandType Application -ErrorAction Stop | Select-Object -First 1).Source
        $expectedFailure = 'Companion Unix artifact must be a regular file with exactly one link.'
        & $linkCommand $lockPath $lockAlias
        Assert-That ($LASTEXITCODE -eq 0) 'Could not create owned shared lock hardlink fixture.'
        try {
            $stat = (Get-Item -LiteralPath $lockAlias -Force).UnixStat
            Assert-That ([string]$stat.ItemType -ceq 'File' -and $stat.HardlinkCount -eq 2) 'Not an actual shared lock hardlink.'
            $failure = $null
            $unexpectedLock = $null
            try { $unexpectedLock = Enter-CompanionArtifactLock $project 100 }
            catch { $failure = $_.Exception.Message }
            finally { if ($unexpectedLock) { $unexpectedLock.Dispose() } }
            Assert-That ($failure -ceq $expectedFailure) 'Hardlinked shared lock reached open or contention.'
            Assert-That ((Get-CompanionFileHash $lockPath) -ceq $lockHash -and
                (Get-CompanionFileHash $lockAlias) -ceq $lockHash) 'Hardlinked shared lock refusal changed bytes.'
        } finally { [IO.File]::Delete($lockAlias) }

        # Metadata only: never invoke OpenOrCreate on a FIFO even if the helper regresses.
        if ($IsLinux) {
            $lockBackup = Join-Path $directory 'ordinary-shared.lock'
            [IO.File]::Move($lockPath, $lockBackup)
            try {
                $fifoCommand = (Get-Command mkfifo -CommandType Application -ErrorAction Stop | Select-Object -First 1).Source
                & $fifoCommand $lockPath
                Assert-That ($LASTEXITCODE -eq 0) 'Could not create owned shared lock FIFO fixture.'
                $stat = (Get-Item -LiteralPath $lockPath -Force).UnixStat
                Assert-That ([string]$stat.ItemType -ceq 'NamedPipe') 'Not an actual shared lock FIFO.'
                $failure = $null
                try { Assert-CompanionPlainItem $lockPath $false -Optional -ExclusiveArtifact }
                catch { $failure = $_.Exception.Message }
                Assert-That ($failure -ceq $expectedFailure) 'Special shared lock did not refuse before open.'
            } finally {
                [IO.File]::Delete($lockPath)
                [IO.File]::Move($lockBackup, $lockPath)
            }
        }
        $lock = Enter-CompanionArtifactLock $project 100
        $lock.Dispose()
        $lock = $null
        Assert-That ((Get-CompanionFileHash $lockPath) -ceq $lockHash) 'Restored ordinary lock changed bytes.'
    }
    if ($IsLinux) {
        $link = Join-Path $project 'src/linked.java'
        New-Item -ItemType SymbolicLink -Path $link -Target $source | Out-Null
        Assert-Throws { Get-CompanionInputFingerprint $project $context.Key } 'linked input must fail, not be traversed'
        Remove-Item -LiteralPath $link
    }
    Write-Host 'Companion artifact freshness synthetic checks passed.'
} finally {
    if ($lock) { $lock.Dispose() }
    Remove-Item Env:GRADLE_USER_HOME,Env:ORG_GRADLE_PROJECT_version,Env:MMC_CLIENT_PF_EMI_REPO,Env:MMC_CLIENT_PF_EMI_SHA256,Env:MMC_CLIENT_MINECRAFT_METADATA_SHA256 -ErrorAction SilentlyContinue
    foreach ($name in $environment.Keys) {
        [Environment]::SetEnvironmentVariable($name, $environment[$name])
    }
    if (Test-Path -LiteralPath $directory) { Remove-Item -LiteralPath $directory -Recurse -Force }
}

& (Join-Path $PSScriptRoot 'client-bundle.test.ps1')
