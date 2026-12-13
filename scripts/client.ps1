# Launch an isolated, offline 26.3 client. The caller owns the graphical slot.
param(
    [Parameter(Mandatory)] [string]$RunDir,
    [ValidateRange(0, 65535)] [int]$Port = 0,
    [ValidatePattern('^[A-Za-z0-9_]{1,16}$')] [string]$Username = 'TestClient',
    [switch]$Uncapped,
    [string]$ConfigFixtureDir
)
$ErrorActionPreference = 'Stop'
$root = [IO.Path]::GetFullPath((Split-Path $PSScriptRoot -Parent))
$cache = Join-Path $root 'cache'
if (-not [IO.Path]::IsPathRooted($RunDir)) { $RunDir = Join-Path $root $RunDir }
$RunDir = [IO.Path]::GetFullPath($RunDir).TrimEnd('\')
if (-not $RunDir.StartsWith($cache.TrimEnd('\') + '\', [StringComparison]::OrdinalIgnoreCase) -or
        (Test-Path -LiteralPath $RunDir)) {
    throw 'Client requires a new run directory beneath cache/.'
}
$current = $RunDir
while ($true) {
    $item = Get-Item -LiteralPath $current -Force -ErrorAction SilentlyContinue
    if ($null -ne $item -and ($item.Attributes -band [IO.FileAttributes]::ReparsePoint)) {
        throw "Client run path contains a reparse point: $current"
    }
    if ($current -eq $root) { break }
    $current = Split-Path $current -Parent
}
if ($env:MODDEDMC_TESTKIT_TOKEN -notmatch '^[0-9a-fA-F]{64,128}$') {
    throw 'Harness must supply a fresh token through the environment.'
}
$common = & git -C $root rev-parse --path-format=absolute --git-common-dir
if ($LASTEXITCODE -ne 0) { throw 'Cannot locate shared repository cache.' }
$sharedCache = Join-Path (Split-Path $common -Parent) 'cache'
$jdk = Join-Path $sharedCache 'jdk-25.0.5+8'
if (-not (Test-Path -LiteralPath (Join-Path $jdk 'bin\javac.exe'))) {
    $jdk = $env:JAVA_HOME
}
if (-not $jdk) { throw 'Minecraft 26.3 requires a Java 25 JDK.' }
$java = Join-Path $jdk 'bin\java.exe'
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
    $stage = [IO.Path]::GetFullPath($ConfigFixtureDir).TrimEnd('\')
    $stageParent = Split-Path $stage -Parent
    if ($stageParent -ne (Split-Path $RunDir -Parent) -or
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
$wrapper = Join-Path $companion 'gradle\wrapper\gradle-wrapper.jar'
. (Join-Path $PSScriptRoot 'client-owned-job.ps1')
$base = @('-classpath', $wrapper, 'org.gradle.wrapper.GradleWrapperMain', '--no-daemon', '--console=plain')
try {
    $code = [ModdedMc.ClientOwnedJob]::Run($java, ($base + @('-p', $companion, 'jar')), $root)
    if ($code -ne 0) { exit $code }
    $jar = Join-Path $companion 'build\libs\moddedmc-companion-0.1.0.jar'
    if (-not (Test-Path -LiteralPath $jar)) { throw 'Companion build did not produce the expected jar.' }
    $env:MODDEDMC_TESTKIT_COMPANION_JAR = $jar
    exit ([ModdedMc.ClientOwnedJob]::Run($java,
        ($base + @('-p', (Join-Path $root 'client-testkit'), 'runClientGameTest')), $root))
} finally {
    Remove-Item Env:MODDEDMC_TESTKIT_TOKEN,Env:MODDEDMC_TESTKIT_COMPANION_JAR -ErrorAction SilentlyContinue
}
