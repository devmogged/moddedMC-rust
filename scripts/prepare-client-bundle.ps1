# Prepare a project-owned, version-pinned stock client bundle from an exact clean checkout.
# Run in a separately trusted build checkout with a provisioned Java/Gradle cache.
# No game launch, Minecraft distribution or resource-pack assets are bundled.
param(
    [Parameter(Mandatory)] [string]$SourceRoot,
    [Parameter(Mandatory)] [ValidatePattern('^[0-9a-f]{40}$')] [string]$Commit,
    [Parameter(Mandatory)] [string]$OutputZip,
    [Parameter(Mandatory)] [string]$JavaHome,
    [Parameter(Mandatory)] [string]$GradleUserHome
)
$ErrorActionPreference = 'Stop'
. (Join-Path $PSScriptRoot 'client-companion-artifact.ps1')
. (Join-Path $PSScriptRoot 'client-bundle.ps1')

$source = Get-ClientBundlePlainPath $SourceRoot $true
$companion = Join-Path $source 'companion'
$testkit = Join-Path $source 'client-testkit'
$runtime = Get-ClientBundleRuntime $companion $testkit
foreach ($project in @($companion,$testkit)) {
    foreach ($generated in @('build','.gradle')) {
        if (Test-Path -LiteralPath (Join-Path $project $generated)) {
            throw 'Bundle producer needs a fresh isolated source checkout without old project build state.'
        }
    }
}
$jdk = Get-ClientBundlePlainPath $JavaHome $true
$gradle = Get-ClientBundlePlainPath $GradleUserHome $true
$windows = $env:OS -eq 'Windows_NT'
$java = Get-ClientBundlePlainPath (Join-Path $jdk $(if ($windows) { 'bin/java.exe' } else { 'bin/java' })) $false
$null = Get-ClientBundlePlainPath (Join-Path $jdk $(if ($windows) { 'bin/javac.exe' } else { 'bin/javac' })) $false
$wrapper = Get-ClientBundlePlainPath (Join-Path $companion 'gradle/wrapper/gradle-wrapper.jar') $false
$null = Get-ClientBundlePlainPath (Join-Path $gradle 'caches') $true
$expected = @(
    'distributionBase=GRADLE_USER_HOME',
    'distributionPath=wrapper/dists',
    'distributionUrl=https\://downloads.gradle.org/distributions/gradle-9.9.1-bin.zip',
    'zipStoreBase=GRADLE_USER_HOME',
    'zipStorePath=wrapper/dists',
    'distributionSha256Sum=d8a18a7a841dd5df825d35a685fad6f2d7f12ac0c280e57b67c27b4a520ba228'
)
$settings = @(Get-Content -LiteralPath (Join-Path $companion 'gradle/wrapper/gradle-wrapper.properties'))
foreach ($property in $expected) {
    $name = $property.Split('=')[0]
    $entries = @($settings | Where-Object { $_.StartsWith($name + '=', [StringComparison]::Ordinal) })
    if ($entries.Count -ne 1 -or $entries[0] -cne $property) {
        throw "Bundle producer requires the supported Gradle wrapper pin: $name."
    }
}
$dist = Join-Path $gradle 'wrapper/dists/gradle-9.9.1-bin/3ls9ph24bttoftw55f7whsyo0'
$null = Get-ClientBundlePlainPath (Join-Path $dist 'gradle-9.9.1-bin.zip.ok') $false
$dirs = @(Get-ChildItem -LiteralPath $dist -Directory -Force)
if ($dirs.Count -ne 1 -or $dirs[0].Name -cne 'gradle-9.9.1') {
    throw 'Bundle producer requires the installed pinned Gradle distribution.'
}
$null = Get-ClientBundlePlainPath (Join-Path $dirs[0].FullName 'lib/gradle-launcher-9.9.1.jar') $false

foreach ($name in @('GIT_DIR','GIT_WORK_TREE','GIT_INDEX_FILE','GIT_OBJECT_DIRECTORY',
        'GIT_ALTERNATE_OBJECT_DIRECTORIES','GIT_REPLACE_REF_BASE','GIT_CONFIG_COUNT','GIT_CONFIG_PARAMETERS',
        'MODDEDMC_TESTKIT_COMPANION_JAR','MODDEDMC_TESTKIT_PREBUILT_JAR','MODDEDMC_TESTKIT_EXTRA_MODS',
        'MODDEDMC_TESTKIT_RIGS','MODDEDMC_TESTKIT_TOKEN','MODDEDMC_TESTKIT_RUN_DIR')) {
    if ([Environment]::GetEnvironmentVariable($name)) { throw "Bundle producer rejects ambient $name." }
}

function Assert-PinnedSource {
    [string]$top = & git --no-replace-objects -C $source rev-parse --show-toplevel
    if ($LASTEXITCODE -ne 0 -or [IO.Path]::GetFullPath($top) -ne $source) {
        throw 'Bundle source must be a checkout root.'
    }
    [string]$head = & git --no-replace-objects -C $source rev-parse --verify HEAD
    if ($LASTEXITCODE -ne 0 -or $head -cne $Commit) { throw 'Bundle source commit changed or does not match.' }
    # Git status may compare clean/process-filter output instead of the actual
    # build input bytes. Inspect effective names only, including config includes.
    $filters = @(& git --no-replace-objects -c 'core.fsmonitor=' -C $source config --includes --name-only --get-regexp '^filter\..*\.(clean|process)$' 2>&1)
    Assert-ClientBundleGitFilterClear $LASTEXITCODE $filters
    # An explicit empty setting disables both legacy hook paths and newer monitors for these index reads.
    $dirty = @(& git --no-replace-objects -c 'core.fsmonitor=' -C $source status --porcelain=v1 --untracked-files=all --ignore-submodules=all)
    if ($LASTEXITCODE -ne 0 -or $dirty.Count -ne 0) { throw 'Bundle source checkout must be clean.' }
    $flags = @(& git --no-replace-objects -c 'core.fsmonitor=' -C $source ls-files -v -- companion client-testkit)
    if ($LASTEXITCODE -ne 0 -or ($flags | Where-Object { $_ -cmatch '^[a-zS] ' })) {
        throw 'Bundle source has skipped or assume-unchanged project inputs.'
    }
    $ignored = @(& git --no-replace-objects -c 'core.fsmonitor=' -C $source ls-files --others --ignored --exclude-standard -- companion client-testkit)
    if ($LASTEXITCODE -ne 0 -or ($ignored | Where-Object { $_ -cnotmatch '^(companion|client-testkit)/(build|\.gradle|run|logs)/' })) {
        throw 'Bundle source has ignored project inputs outside generated directories.'
    }
}

$preference = $ErrorActionPreference
try {
    $ErrorActionPreference = 'Continue'
    $javaVersion = (& $java -version 2>&1 | Out-String)
    $javaCode = $LASTEXITCODE
} finally { $ErrorActionPreference = $preference }
if ($javaCode -ne 0 -or $javaVersion -notmatch 'version "25(?:\.|")') { throw 'Bundle producer requires Java 25.' }

# Temporary project-owned copies prevent another Gradle invocation replacing
# a build/libs artifact between its exact build and creation of the bundle.
if (-not [IO.Path]::IsPathRooted($OutputZip)) { throw 'OutputZip must be absolute.' }
$destination = [IO.Path]::GetFullPath($OutputZip)
$parent = Get-ClientBundlePlainPath (Split-Path $destination -Parent) $true
$comparison = if ($windows) { [StringComparison]::OrdinalIgnoreCase } else { [StringComparison]::Ordinal }
if ($parent.Equals($source,$comparison) -or $parent.StartsWith($source.TrimEnd([char[]]@('/', '\')) + [IO.Path]::DirectorySeparatorChar,$comparison)) {
    throw 'Bundle output must be outside the clean source checkout.'
}
if (Test-Path -LiteralPath $destination) { throw 'Refusing to overwrite an existing client bundle.' }
$scratch = Join-Path $parent ('.client-bundle-build-' + [guid]::NewGuid().ToString('N'))
$scratch = New-ClientBundleFreshDirectory $scratch
$oldJava = $env:JAVA_HOME
$oldGradle = $env:GRADLE_USER_HOME
try {
    $env:JAVA_HOME = $jdk
    $env:GRADLE_USER_HOME = $gradle
    $context = Get-CompanionBuildContext $companion $jdk $javaVersion $true
    if (-not $context.Cacheable) { throw 'Bundle producer requires a stock Gradle/JDK context without overrides.' }
    Assert-PinnedSource
    $companionInput = Get-CompanionInputFingerprint $companion $context.Key
    $testkitInput = Get-CompanionInputFingerprint $testkit $context.Key
    $companionVersion = Get-ClientBundleProjectProperty $companion 'version'
    $testkitVersion = Get-ClientBundleProjectProperty $testkit 'version'
    $initial = [pscustomobject]@{
        minecraft = $runtime.minecraft
        loader = $runtime.loader
        companion_version = $companionVersion
        testkit_version = $testkitVersion
    }
    foreach ($kind in @('companion','testkit')) {
        $project = if ($kind -ceq 'companion') { $companion } else { $testkit }
        $version = if ($kind -ceq 'companion') { $companionVersion } else { $testkitVersion }
        $lock = Enter-CompanionArtifactLock $project
        try {
            $build = Join-Path $project 'build'
            if (@(Get-ChildItem -LiteralPath $build -Force | Where-Object { $_.Name -cne '.moddedmc-client-jar.lock' }).Count -ne 0) {
                throw 'Unexpected pre-existing build output in bundle source.'
            }
            $gradleArgs = @('-classpath', $wrapper, 'org.gradle.wrapper.GradleWrapperMain',
                '--no-daemon', '--console=plain', '--gradle-user-home', $gradle, '--offline',
                '-Dorg.gradle.java.installations.auto-download=false',
                '--no-build-cache', '--no-configuration-cache', '--rerun-tasks', '-p', $project, 'jar')
            & $java @gradleArgs
            if ($LASTEXITCODE -ne 0) { throw "Bundle $kind Gradle jar build failed." }
            $original = Get-ClientBundlePlainPath (Join-Path $project "build/libs/moddedmc-$kind-$version.jar") $false -ExclusiveArtifact
            $copy = Join-Path $scratch "$kind.jar"
            Get-ClientBundleJarMetadata $original $kind $initial
            $oldHash = Get-CompanionFileHash $original
            $reader = [IO.File]::Open($original,[IO.FileMode]::Open,[IO.FileAccess]::Read,[IO.FileShare]::Read)
            try {
                if ((Get-ClientBundleStreamHash $reader) -cne $oldHash) { throw "Bundle $kind JAR changed before copying." }
                $writer = [IO.File]::Open($copy,[IO.FileMode]::CreateNew,[IO.FileAccess]::Write,[IO.FileShare]::None)
                try { Copy-ClientBundleBytes $reader $writer $reader.Length 64MB } finally { $writer.Dispose() }
                if ((Get-ClientBundleStreamHash $reader) -cne $oldHash) { throw "Bundle $kind JAR changed during copying." }
            } finally { $reader.Dispose() }
            if ((Get-CompanionFileHash $copy) -cne $oldHash) { throw "Bundle $kind immutable copy mismatch." }
            Get-ClientBundleJarMetadata $copy $kind $initial
        } finally { $lock.Dispose() }
    }
    Assert-PinnedSource
    $afterContext = Get-CompanionBuildContext $companion $jdk $javaVersion $true
    if ((Get-CompanionInputFingerprint $companion $afterContext.Key) -cne $companionInput -or
            (Get-CompanionInputFingerprint $testkit $afterContext.Key) -cne $testkitInput) {
        throw 'Bundle source or Gradle context changed during the builds.'
    }
    $c = Join-Path $scratch 'companion.jar'
    $t = Join-Path $scratch 'testkit.jar'
    $manifest = [pscustomobject]@{
        schema = 1
        runtime = Get-ClientBundleRuntimeId $runtime.minecraft
        minecraft = $runtime.minecraft
        loader = $runtime.loader
        loom = $runtime.loom
        fabric_api = $runtime.fabric_api
        companion_commit = $Commit
        testkit_commit = $Commit
        companion_input_sha256 = $companionInput
        testkit_input_sha256 = $testkitInput
        companion_version = $companionVersion
        testkit_version = $testkitVersion
        companion_sha256 = Get-CompanionFileHash $c
        testkit_sha256 = Get-CompanionFileHash $t
        companion_bytes = (Get-Item -LiteralPath $c).Length
        testkit_bytes = (Get-Item -LiteralPath $t).Length
    }
    New-ClientBundleArchive $destination $c $t $manifest
} finally {
    $env:JAVA_HOME = $oldJava
    $env:GRADLE_USER_HOME = $oldGradle
    # The temporary directory is exclusively ours, with only these fixed files.
    foreach ($name in @('companion.jar','testkit.jar')) {
        $file = Join-Path $scratch $name
        if (Test-Path -LiteralPath $file -PathType Leaf) { [IO.File]::Delete($file) }
    }
    [IO.Directory]::Delete($scratch, $false)
}
