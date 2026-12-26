# Launch the pinned 1.21.1 oracle client, never a personal launcher profile.
# The harness owns the graphical slot, process tree and per-run secret.
param(
    [Parameter(Mandatory)] [string]$RunDir,
    [ValidateRange(0, 65535)] [int]$Port = 0,
    [ValidatePattern('^[A-Za-z0-9_]{1,16}$')] [string]$Username = 'ReferenceTest',
    [string]$OracleDir,
    [ValidateSet('create', 'legendary_monsters')] [string]$Release = 'create',
    [switch]$Uncapped,
    [switch]$PrepareOnly,
    [switch]$BootstrapSmoke
)
$ErrorActionPreference = 'Stop'
$Release = $Release.ToLowerInvariant()
$root = [IO.Path]::GetFullPath((Split-Path $PSScriptRoot -Parent))
$cache = Join-Path $root 'cache'
$separator = [IO.Path]::DirectorySeparatorChar
$comparison = if ($IsLinux) { [StringComparison]::Ordinal } else { [StringComparison]::OrdinalIgnoreCase }
$project = Join-Path $root 'reference-client-testkit'

function Assert-PlainCachePath([string]$Path) {
    $full = [IO.Path]::GetFullPath($Path).TrimEnd($separator)
    $prefix = $cache.TrimEnd($separator) + $separator
    if (-not [string]::Equals($full, $cache, $comparison) -and -not $full.StartsWith($prefix, $comparison)) {
        throw "Reference client paths must be under $cache"
    }
    # Do not trust existing junctions/symlinks, including the cache root itself.
    $current = $full
    while ($true) {
        $item = Get-Item -LiteralPath $current -Force -ErrorAction SilentlyContinue
        if ($null -ne $item -and ($item.Attributes -band [IO.FileAttributes]::ReparsePoint)) {
            throw "Reference client path contains a reparse point: $current"
        }
        if ([string]::Equals($current, $root, $comparison)) { break }
        $current = Split-Path $current -Parent
    }
    return $full
}

if ($IsLinux -and -not $PrepareOnly) {
    if ($BootstrapSmoke) { throw 'Run graphical Linux checks through the client harness.' }
    . (Join-Path $PSScriptRoot 'client-graphics.ps1')
}
if ($PrepareOnly -and $BootstrapSmoke) { throw 'Choose preparation or a graphical smoke run.' }
if (-not $PrepareOnly -and -not $BootstrapSmoke -and $env:MODDEDMC_TESTKIT_TOKEN -notmatch '^[0-9a-fA-F]{64,}$') {
    throw 'Reference wire launch requires the harness-owned graphical slot and per-run token.'
}
if (-not [IO.Path]::IsPathRooted($RunDir)) { $RunDir = Join-Path $root $RunDir }
$RunDir = Assert-PlainCachePath $RunDir
if ($RunDir -eq $cache -or (Test-Path -LiteralPath $RunDir)) {
    throw 'Reference client requires a new run directory below cache/.'
}

if (-not $OracleDir -and $Release -eq 'legendary_monsters') {
    $OracleDir = Join-Path $cache 'harness-oracle\legendary-neoforge-1.21.1'
}
if (-not $OracleDir) {
    $common = & git -C $root rev-parse --path-format=absolute --git-common-dir
    if ($LASTEXITCODE -ne 0) { throw 'Cannot locate the shared repository cache.' }
    $OracleDir = Join-Path (Split-Path $common -Parent) 'cache\harness-oracle\create-neoforge-1.21.1'
}
$OracleDir = [IO.Path]::GetFullPath($OracleDir)
$descriptor = Get-Content -LiteralPath (Join-Path $OracleDir 'oracle.json') -Raw | ConvertFrom-Json
if ($descriptor.minecraft -ne '1.21.1') { throw 'Expected the Minecraft 1.21.1 oracle.' }
if ($Release -eq 'legendary_monsters') {
    $releaseJar = Join-Path $OracleDir 'mods\legendary_monsters-2.2.4 MC 1.21.1.jar'
    $expectedHash = '5A659453D7F439F36A1CDF0CB74EB29CFA98D2B6C693424157E2B67ECB16E136'
} else {
    $releaseJar = Join-Path $OracleDir 'mods\create-1.21.1-6.0.10.jar'
    $expectedHash = 'EF87FE5709F1BA1F5B8BB20A2925B5AFB4669E178FD6D8BF10C167759EEFE37A'
}
if ((Get-FileHash -LiteralPath $releaseJar -Algorithm SHA256).Hash -ne $expectedHash) {
    throw "$Release jar does not match the pinned oracle artifact."
}

$java = $descriptor.java
if (-not $java) { $java = (Get-Command java -ErrorAction Stop).Source }
elseif (-not [IO.Path]::IsPathRooted($java)) { $java = Join-Path $OracleDir $java }
$java = (Get-Item -LiteralPath $java).FullName
$javaHome = Split-Path (Split-Path $java -Parent) -Parent
$javacPath = if ($IsLinux) { 'bin/javac' } else { 'bin\javac.exe' }
if (-not (Test-Path -LiteralPath (Join-Path $javaHome $javacPath))) {
    throw 'The reference client needs the oracle Java 21 JDK, not a JRE.'
}
# Java prints its version on stderr; PowerShell 5.1 treats native stderr as errors.
$oldPreference = $ErrorActionPreference
try {
    $ErrorActionPreference = 'Continue'
    $version = (& $java -version 2>&1 | Out-String)
    $code = $LASTEXITCODE
} finally { $ErrorActionPreference = $oldPreference }
if ($code -ne 0 -or $version -notmatch 'version "21(?:\.|\")') { throw 'Reference client needs Java 21.' }

$bootstrap = Assert-PlainCachePath (Join-Path $cache 'client-reference-bootstrap')
$wrapper = Assert-PlainCachePath (Join-Path $bootstrap 'gradle\wrapper')
[IO.Directory]::CreateDirectory($wrapper) | Out-Null
$wrapperJar = Assert-PlainCachePath (Join-Path $wrapper 'gradle-wrapper.jar')
$wrapperProperties = Assert-PlainCachePath (Join-Path $wrapper 'gradle-wrapper.properties')
Copy-Item -LiteralPath (Join-Path $root 'companion\gradle\wrapper\gradle-wrapper.jar') -Destination $wrapperJar -Force
Copy-Item -LiteralPath (Join-Path $project 'gradle-wrapper.properties') -Destination $wrapperProperties -Force

if ($Release -eq 'create') {
    # Extract only the exact release's three bundled libraries for javac. They are
    # compileOnly; the runtime still loads the untouched Create release through FML.
    $oracleLibs = Assert-PlainCachePath (Join-Path $bootstrap 'oracle-libs')
    [IO.Directory]::CreateDirectory($oracleLibs) | Out-Null
    Add-Type -AssemblyName System.IO.Compression.FileSystem
    $archive = [IO.Compression.ZipFile]::OpenRead($releaseJar)
    try {
        foreach ($name in @('flywheel-neoforge-1.21.1-1.0.6.jar', 'ponder-neoforge-1.0.82+mc1.21.1.jar', 'Registrate-MC1.21-1.3.0+67.jar')) {
            $entry = $archive.GetEntry("META-INF/jarjar/$name")
            if ($null -eq $entry) { throw "Pinned Create library missing: $name" }
            $destination = Assert-PlainCachePath (Join-Path $oracleLibs $name)
            [IO.Compression.ZipFileExtensions]::ExtractToFile($entry, $destination, $true)
        }
    } finally { $archive.Dispose() }
}

[IO.Directory]::CreateDirectory((Split-Path $RunDir -Parent)) | Out-Null
New-Item -ItemType Directory -Path $RunDir | Out-Null
$game = Join-Path $RunDir 'game'
[IO.Directory]::CreateDirectory((Join-Path $game 'mods')) | Out-Null
[IO.Directory]::CreateDirectory((Join-Path $game 'config')) | Out-Null
Copy-Item -LiteralPath $releaseJar -Destination (Join-Path $game 'mods')
# NeoForge otherwise creates an early loading window before any testkit mixin
# can set focus hints. The real client window remains 1280 x 720.
[IO.File]::WriteAllText((Join-Path $game 'config\fml.toml'), "earlyWindowControl = false`n")
$fps = if ($Uncapped) { 260 } else { 60 }
[IO.File]::WriteAllText((Join-Path $game 'options.txt'), @"
version:3955
renderDistance:6
simulationDistance:6
maxFps:$fps
enableVsync:false
fullscreen:false
pauseOnLostFocus:false
onboardAccessibility:false
guiScale:2
tutorialStep:none
joinedFirstServer:true
hideBundleTutorial:true
skipMultiplayerWarning:true
realmsNotifications:false
narrator:0
narratorHotkey:false
telemetryOptInExtra:false
bobView:false
fovEffectScale:0.0
"@)

$env:JAVA_HOME = $javaHome
$env:MODDEDMC_TESTKIT_RUN_DIR = $RunDir
$env:MODDEDMC_TESTKIT_PORT = [string]$Port
$env:MODDEDMC_TESTKIT_USERNAME = $Username
$tasks = if ($PrepareOnly) { @('classes', 'prepareClientRun') } else { @('runClient') }
if (-not $IsLinux) { . (Join-Path $PSScriptRoot 'client-owned-job.ps1') }
$arguments = @('-classpath', $wrapperJar, 'org.gradle.wrapper.GradleWrapperMain', '-p', $project,
    "-PreferenceGameDirectory=$game", "-PreferenceUsername=$Username",
    "-PreferenceProfile=$Release")
if ($Release -eq 'create') {
    $arguments += @("-PreferenceOracleJar=$releaseJar", "-PreferenceOracleLibs=$oracleLibs")
}
$arguments += $tasks
$arguments += '--console=plain'
if ($IsLinux) {
    $arguments += '--no-daemon'
    if ($PrepareOnly) {
        & $java @arguments
        exit $LASTEXITCODE
    }
    Remove-Item Env:MODDEDMC_TESTKIT_BOOTSTRAP_SMOKE -ErrorAction SilentlyContinue
    $windowManager = $null
    try {
        $windowManager = Start-StockWindowManager
        exit (Invoke-StockJava $arguments)
    } finally {
        Remove-Item Env:MODDEDMC_TESTKIT_TOKEN -ErrorAction SilentlyContinue
        Close-StockProcess $windowManager
    }
}
if ($PrepareOnly) { exit ([ModdedMc.ClientOwnedJob]::Run($java, $arguments, $root)) }
if (-not $BootstrapSmoke) {
    Remove-Item Env:MODDEDMC_TESTKIT_BOOTSTRAP_SMOKE -ErrorAction SilentlyContinue
    exit ([ModdedMc.ClientOwnedJob]::Run($java, $arguments, $root))
}

# Manual smoke runs use exactly B's machine-wide file lock. The protocol
# launch above is called with the harness already holding it.
$slot = [IO.File]::Open((Join-Path $env:PUBLIC 'moddedmc-harness-client-slot.lock'),
    [IO.FileMode]::OpenOrCreate, [IO.FileAccess]::ReadWrite, [IO.FileShare]::ReadWrite)
$held = $false
try {
    $slot.Lock(0, 1)
    $held = $true
    $bytes = New-Object byte[] 32
    $rng = [Security.Cryptography.RandomNumberGenerator]::Create()
    try { $rng.GetBytes($bytes) } finally { $rng.Dispose() }
    $env:MODDEDMC_TESTKIT_TOKEN = ([BitConverter]::ToString($bytes)).Replace('-', '').ToLowerInvariant()
    $env:MODDEDMC_TESTKIT_BOOTSTRAP_SMOKE = '1'
    $code = [ModdedMc.ClientOwnedJob]::Run($java, $arguments, $root)
    if ($code -ne 0) { exit $code }
    if (-not (Test-Path -LiteralPath (Join-Path $RunDir 'screenshots\bootstrap.png')) -or
        -not (Select-String -LiteralPath (Join-Path $game 'logs\latest.log') -SimpleMatch 'REFERENCE BOOTSTRAP PASS' -Quiet)) {
        throw 'Reference client exited without passing the framebuffer smoke.'
    }
    Write-Host "Reference bootstrap passed: $RunDir\screenshots\bootstrap.png"
} finally {
    Remove-Item Env:MODDEDMC_TESTKIT_TOKEN,Env:MODDEDMC_TESTKIT_BOOTSTRAP_SMOKE -ErrorAction SilentlyContinue
    if ($held) { $slot.Unlock(0, 1) }
    $slot.Dispose()
}
