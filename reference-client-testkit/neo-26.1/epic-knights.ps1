# One isolated 26.1.2 client. The harness owns the graphical slot and per-run token.
param(
    [Parameter(Mandatory)] [string]$RunDir,
    [ValidateRange(0, 65535)] [int]$Port = 0,
    [ValidatePattern('^[A-Za-z0-9_]{1,16}$')] [string]$Username = 'TestClient',
    [switch]$Uncapped
)
$ErrorActionPreference = 'Stop'
$root = Split-Path (Split-Path $PSScriptRoot -Parent) -Parent
$cache = Join-Path $root 'cache'
$oracle = Join-Path $cache 'ek-reference'
if ($env:MODDEDMC_TESTKIT_TOKEN -notmatch '^[0-9a-fA-F]{64,128}$') {
    throw 'Launch the reference client with moddedmc-harness client.'
}
if (-not [IO.Path]::IsPathRooted($RunDir)) { $RunDir = Join-Path $root $RunDir }
$RunDir = [IO.Path]::GetFullPath($RunDir).TrimEnd('\')
if (-not $RunDir.StartsWith("$cache\", [StringComparison]::OrdinalIgnoreCase) -or
        (Test-Path -LiteralPath $RunDir)) {
    throw 'A fresh reference run directory under cache/ is required.'
}
$current = $RunDir
while ($current -ne $root) {
    $item = Get-Item -LiteralPath $current -Force -ErrorAction SilentlyContinue
    if ($null -ne $item -and ($item.Attributes -band [IO.FileAttributes]::ReparsePoint)) {
        throw "Reference run path contains a reparse point: $current"
    }
    $current = Split-Path $current -Parent
}

$java = Join-Path $env:JAVA_HOME 'bin\java.exe'
if (-not (Test-Path -LiteralPath (Join-Path $env:JAVA_HOME 'bin\javac.exe')) -or
        -not (Select-String -LiteralPath (Join-Path $env:JAVA_HOME 'release') -Pattern '^JAVA_VERSION="25[."]' -Quiet)) {
    throw 'Set JAVA_HOME to the Java 25 JDK used to prepare the oracle.'
}
$mods = Get-Content -Raw -LiteralPath (Join-Path $PSScriptRoot 'epic-knights.json') | ConvertFrom-Json

[IO.Directory]::CreateDirectory((Split-Path $RunDir -Parent)) | Out-Null
New-Item -ItemType Directory -Path $RunDir | Out-Null
$game = Join-Path $RunDir 'game'
[IO.Directory]::CreateDirectory((Join-Path $game 'mods')) | Out-Null
[IO.Directory]::CreateDirectory((Join-Path $game 'config')) | Out-Null
foreach ($entry in $mods.PSObject.Properties.Value) {
    $name = $entry.file
    $dest = Join-Path $game "mods\$name"
    [IO.File]::Copy((Join-Path $oracle "mods\$name"), $dest, $false)
    if ((Get-FileHash -Algorithm SHA256 -LiteralPath $dest).Hash -ne $entry.sha256) {
        throw "Reference dependency mismatch: $name"
    }
}
# Disable FML's early window. WindowMixin covers the subsequent GLFW window.
[IO.File]::WriteAllText((Join-Path $game 'config\fml.toml'), "earlyWindowControl = false`nversionCheck = false`n")
$fps = if ($Uncapped) { 260 } else { 60 }
[IO.File]::WriteAllText((Join-Path $game 'options.txt'), @"
version:4790
renderDistance:6
simulationDistance:6
maxFps:$fps
enableVsync:false
fullscreen:false
pauseOnLostFocus:false
onboardAccessibility:false
tutorialStep:none
joinedFirstServer:true
skipMultiplayerWarning:true
narrator:0
narratorHotkey:false
realmsNotifications:false
telemetryOptInExtra:false
bobView:false
guiScale:2
"@)

$env:MODDEDMC_TESTKIT_RUN_DIR = $RunDir
$env:MODDEDMC_TESTKIT_PORT = "$Port"
$env:MODDEDMC_TESTKIT_USERNAME = $Username
. (Join-Path $root 'scripts\client-owned-job.ps1')
$arguments = @('-classpath', (Join-Path $root 'companion\gradle\wrapper\gradle-wrapper.jar'),
    'org.gradle.wrapper.GradleWrapperMain', '-p', $PSScriptRoot,
    '--project-cache-dir', (Join-Path $cache 'neo-26.1-testkit\project-cache'),
    '--no-daemon', '--console=plain', '--max-workers', '4',
    "-PreferenceGameDirectory=$game", "-PreferenceUsername=$Username", 'runClient')
exit ([ModdedMc.ClientOwnedJob]::Run($java, $arguments, $root))
