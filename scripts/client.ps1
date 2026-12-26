# Launch an isolated, offline 26.3 client. The caller owns the graphical slot.
param(
    [Parameter(Mandatory)] [string]$RunDir,
    [ValidateRange(0, 65535)] [int]$Port = 0,
    [ValidatePattern('^[A-Za-z0-9_]{1,16}$')] [string]$Username = 'TestClient',
    [switch]$Uncapped,
    [string]$ConfigFixtureDir
)
$ErrorActionPreference = 'Stop'
$windows = $IsWindows -or $PSVersionTable.PSEdition -eq 'Desktop'
if (-not $windows -and (-not $IsLinux -or $env:MODDEDMC_TESTKIT_OWNED_LINUX -ne '1')) {
    throw 'Linux stock clients require the owning moddedmc-harness supervisor.'
}
if ($IsLinux -and ($env:MODDEDMC_TESTKIT_OWNED_XVFB -ne '1' -or
        $env:DISPLAY -cnotmatch '^:\d+(\.\d+)?$' -or
        -not $env:XAUTHORITY -or -not (Test-Path -LiteralPath $env:XAUTHORITY -PathType Leaf) -or
        ([IO.File]::GetUnixFileMode($env:XAUTHORITY) -band 63) -ne 0)) {
    throw 'Linux stock clients require the harness-owned authenticated Xvfb display.'
}
$pathComparison = if ($windows) { [StringComparison]::OrdinalIgnoreCase } else { [StringComparison]::Ordinal }
$directorySeparators = [char[]]@([IO.Path]::DirectorySeparatorChar, [IO.Path]::AltDirectorySeparatorChar)
$root = [IO.Path]::GetFullPath((Split-Path $PSScriptRoot -Parent))
$cache = Join-Path $root 'cache'
$bundleVariables = @('MMC_CLIENT_BUNDLE','MMC_CLIENT_BUNDLE_SHA256','MMC_CLIENT_COMPANION_COMMIT','MMC_CLIENT_TESTKIT_COMMIT')
$prebuiltBundle = @($bundleVariables | Where-Object { $null -ne [Environment]::GetEnvironmentVariable($_) }).Count -gt 0
if ($null -ne [Environment]::GetEnvironmentVariable('MODDEDMC_TESTKIT_PREBUILT_JAR')) {
    throw 'The prebuilt testkit jar is set only by the owning launcher.'
}
if ($prebuiltBundle) {
    foreach ($name in $bundleVariables) {
        if (-not [Environment]::GetEnvironmentVariable($name)) { throw "Prebuilt client requires $name." }
    }
    if ($env:MMC_CLIENT_OFFLINE -ne '1') { throw 'Prebuilt client requires the provisioned offline runtime.' }
    if ($env:MODDEDMC_TESTKIT_RIGS -eq '1' -or $env:MODDEDMC_TESTKIT_EXTRA_MODS -or
            $env:MMC_CLIENT_GRADLE_DAEMON -eq '1' -or $env:MMC_CLIENT_REBUILD_COMPANION -eq '1') {
        throw 'Prebuilt stock client v1 rejects extra client mods, daemon or source rebuild options.'
    }
}
# Optional exact code-only Linux runtime repository; settings.gradle verifies
# every pinned local file before exposing these 11 versions to the resolver.
$nativeMirrorVars = @('MMC_CLIENT_LINUX_NATIVES_REPO','MMC_CLIENT_LINUX_NATIVES_SHA256')
if (@($nativeMirrorVars | Where-Object { $null -ne [Environment]::GetEnvironmentVariable($_) }).Count -gt 0) {
    if (-not $IsLinux -or $env:MMC_CLIENT_OFFLINE -ne '1' -or
            $env:MMC_CLIENT_LINUX_NATIVES_SHA256 -cne '755d781765e4b2ac5530494373f619fa64fef7c5e68e40f206dff2b1e8e9dc8e' -or
            -not $env:MMC_CLIENT_LINUX_NATIVES_REPO -or
            -not [IO.Path]::IsPathFullyQualified($env:MMC_CLIENT_LINUX_NATIVES_REPO) -or
            [IO.Path]::GetFullPath($env:MMC_CLIENT_LINUX_NATIVES_REPO) -cne $env:MMC_CLIENT_LINUX_NATIVES_REPO -or
            -not (Test-Path -LiteralPath $env:MMC_CLIENT_LINUX_NATIVES_REPO -PathType Container)) {
        throw 'Use the exact provisioned Linux native mirror and its SHA-256 with offline stock.'
    }
}
# Optional private software mixer; normal desktop/physical audio is unchanged.
$headlessAudio = $null -ne [Environment]::GetEnvironmentVariable('MMC_CLIENT_HEADLESS_AUDIO')
$pulseChildVariables = @('PULSE_SERVER','PULSE_COOKIE','PULSE_SINK','PULSE_CLIENTCONFIG','ALSOFT_DRIVERS')
if ($headlessAudio) {
    if (-not $IsLinux -or $env:MMC_CLIENT_HEADLESS_AUDIO -cne 'pulse' -or
            $env:MMC_CLIENT_OFFLINE -ne '1' -or $env:MMC_CLIENT_GRADLE_DAEMON -eq '1' -or
            @($pulseChildVariables + @('ALSOFT_CONF','ALSOFT_LOCAL_PATH','PULSE_RUNTIME_PATH','PULSE_STATE_PATH') |
                Where-Object { $null -ne [Environment]::GetEnvironmentVariable($_) }).Count -ne 0) {
        throw 'Owned Linux Pulse audio requires an explicit offline launch without ambient audio or shared daemon overrides.'
    }
}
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
if ($windows) {
    . (Join-Path $PSScriptRoot 'client-owned-job.ps1')
}
function New-StockProcessInfo([string]$Program, [string[]]$Arguments, [hashtable]$Environment) {
    $info = [Diagnostics.ProcessStartInfo]::new($Program)
    $info.UseShellExecute = $false
    $info.WorkingDirectory = $root
    foreach ($argument in $Arguments) { $info.ArgumentList.Add($argument) }
    foreach ($key in $Environment.Keys) { $info.Environment[$key] = $Environment[$key] }
    return $info
}
function Close-StockProcess([Diagnostics.Process]$Process) {
    if ($null -eq $Process) { return }
    try {
        if (-not $Process.HasExited) {
            $Process.Kill()
            if (-not $Process.WaitForExit(1500)) { throw 'An owned graphical process did not exit.' }
        }
    } finally { $Process.Dispose() }
}
function Initialize-StockWindowManagerCheck {
    # Query the actual X server, never a focus-mutating command or a user's display.
    Add-Type -TypeDefinition @'
using System;
using System.Runtime.InteropServices;

namespace ModdedMc {
    public static class LinuxWindowManager {
        private const string X11 = "libX11.so.6";
        private static readonly UIntPtr WindowAtom = new UIntPtr(33);
        [DllImport(X11)] private static extern IntPtr XOpenDisplay(IntPtr name);
        [DllImport(X11)] private static extern int XCloseDisplay(IntPtr display);
        [DllImport(X11)] private static extern UIntPtr XDefaultRootWindow(IntPtr display);
        [DllImport(X11)] private static extern UIntPtr XInternAtom(IntPtr display, string name, int onlyIfExists);
        [DllImport(X11)] private static extern int XFree(IntPtr data);
        [DllImport(X11)] private static extern int XGetWindowProperty(
            IntPtr display, UIntPtr window, UIntPtr property, IntPtr offset, IntPtr length,
            int delete, UIntPtr requestedType, out UIntPtr actualType, out int format,
            out UIntPtr count, out UIntPtr remaining, out IntPtr data);

        private static UIntPtr ReadCheck(IntPtr display, UIntPtr window, UIntPtr property) {
            int status = XGetWindowProperty(display, window, property, IntPtr.Zero, new IntPtr(1),
                0, WindowAtom, out var actual, out var format, out var count, out var remaining, out var data);
            try {
                if (status != 0 || actual != WindowAtom || format != 32 ||
                        count.ToUInt64() != 1 || remaining != UIntPtr.Zero || data == IntPtr.Zero) {
                    return UIntPtr.Zero;
                }
                // Xlib expands 32-bit properties to native unsigned long here.
                return new UIntPtr(unchecked((uint)Marshal.ReadIntPtr(data).ToInt64()));
            } finally {
                if (data != IntPtr.Zero) XFree(data);
            }
        }

        public static bool HasSupportingWindow() {
            var display = XOpenDisplay(IntPtr.Zero);
            if (display == IntPtr.Zero) return false;
            try {
                var property = XInternAtom(display, "_NET_SUPPORTING_WM_CHECK", 1);
                if (property == UIntPtr.Zero) return false;
                var root = XDefaultRootWindow(display);
                var supporting = ReadCheck(display, root, property);
                return supporting.ToUInt64() > 1 && supporting != root &&
                    ReadCheck(display, supporting, property) == supporting;
            } finally {
                XCloseDisplay(display);
            }
        }
    }
}
'@
}
function Start-StockWindowManager {
    $private = Join-Path $RunDir 'x11'
    [IO.Directory]::CreateDirectory($private) | Out-Null
    $wmEnv = @{ XDG_CONFIG_HOME = $private; XDG_CACHE_HOME = $private }
    if ($env:MMC_CLIENT_OPENBOX_HOME) {
        if (-not [IO.Path]::IsPathFullyQualified($env:MMC_CLIENT_OPENBOX_HOME)) {
            throw 'MMC_CLIENT_OPENBOX_HOME must be an absolute, provisioned tools directory.'
        }
        $tools = [IO.Path]::GetFullPath($env:MMC_CLIENT_OPENBOX_HOME)
        $openbox = Join-Path $tools 'usr/bin/openbox'
        $config = Join-Path $tools 'etc/xdg'
        $machineLib = if ([Runtime.InteropServices.RuntimeInformation]::OSArchitecture -eq 'Arm64') {
            'aarch64-linux-gnu'
        } else { 'x86_64-linux-gnu' }
        $wmEnv.LD_LIBRARY_PATH = (Join-Path $tools "usr/lib/$machineLib") + ':' +
            (Join-Path $tools "lib/$machineLib")
        $wmEnv.XDG_DATA_DIRS = (Join-Path $tools 'usr/share') + ':/usr/share'
    } else {
        $openbox = Get-Command openbox -CommandType Application -ErrorAction SilentlyContinue |
            Select-Object -First 1 -ExpandProperty Source
        $config = '/etc/xdg'
    }
    $rc = Join-Path $config 'openbox/rc.xml'
    if (-not $openbox -or -not (Test-Path -LiteralPath $openbox -PathType Leaf) -or
            -not (Test-Path -LiteralPath $rc -PathType Leaf)) {
        throw 'Linux stock clients need Openbox; provide the isolated tool root or the installed runtime.'
    }
    Initialize-StockWindowManagerCheck
    $wmEnv.XDG_CONFIG_DIRS = $config
    $info = New-StockProcessInfo $openbox @('--sm-disable', '--config-file', $rc) $wmEnv
    $wm = [Diagnostics.Process]::Start($info)
    try {
        $until = [Diagnostics.Stopwatch]::StartNew()
        while (-not $wm.HasExited -and $until.Elapsed.TotalSeconds -lt 5) {
            if ([ModdedMc.LinuxWindowManager]::HasSupportingWindow()) { return $wm }
            Start-Sleep -Milliseconds 40
        }
        throw 'Owned Openbox did not establish a valid EWMH window manager on the private display.'
    } catch {
        Close-StockProcess $wm
        throw
    }
}
# Use only provisioned local code tools and the launcher's private socket.
function Get-StockPulseList($Audio, [ValidateSet('sinks','sink-inputs')][string]$Kind) {
    $info = New-StockProcessInfo $Audio.Pactl @("--server=$($Audio.Server)", '--format=json', 'list', $Kind) @{}
    $info.Environment.Clear()
    foreach ($key in $Audio.Environment.Keys) { $info.Environment[$key] = $Audio.Environment[$key] }
    $info.WorkingDirectory = $Audio.Directory
    $info.RedirectStandardOutput = $true
    $info.RedirectStandardError = $true
    $process = [Diagnostics.Process]::Start($info)
    try {
        $outTask = $process.StandardOutput.ReadToEndAsync()
        $errTask = $process.StandardError.ReadToEndAsync()
        if (-not $process.WaitForExit(1500)) { throw 'Owned Pulse control timed out.' }
        $raw = $outTask.GetAwaiter().GetResult()
        $null = $errTask.GetAwaiter().GetResult()
        if ($process.ExitCode -ne 0 -or $raw.Length -gt 65536) {
            throw 'Owned Pulse control failed.'
        }
        return ($raw | ConvertFrom-Json -AsHashtable)
    } finally { Close-StockProcess $process }
}
function Test-StockPulseInput($Stream, [int]$SinkIndex, [int]$GameProcessId) {
    if ($null -eq $Stream.index -or $Stream.index -lt 0 -or $Stream.sink -ne $SinkIndex -or $Stream.driver -cne 'protocol-native.c' -or
            $Stream.mute -isnot [bool] -or $Stream.mute -or
            $Stream.corked -isnot [bool] -or $Stream.corked -or
            $Stream.properties -isnot [Collections.IDictionary] -or
            $Stream.properties['application.process.binary'] -cne 'java' -or
            $Stream.properties['application.process.id'] -cne [string]$GameProcessId -or
            $Stream.volume -isnot [Collections.IDictionary] -or $Stream.volume.Count -ne 2) {
        return $false
    }
    return @($Stream.volume.Values | Where-Object { $_.value -gt 0 }).Count -eq 2
}
function Close-StockPulseAudio($Audio) {
    if ($null -eq $Audio) { return }
    try { Close-StockProcess $Audio.Process } finally {
        foreach ($name in $pulseChildVariables) { Remove-Item -LiteralPath "Env:$name" -ErrorAction SilentlyContinue }
        [IO.Directory]::Delete($Audio.Directory, $true)
    }
}
function Start-StockPulseAudio {
    $pulse = Get-Command pulseaudio -CommandType Application -ErrorAction SilentlyContinue |
        Select-Object -First 1 -ExpandProperty Source
    $pactl = Get-Command pactl -CommandType Application -ErrorAction SilentlyContinue |
        Select-Object -First 1 -ExpandProperty Source
    if (-not $pulse -or -not $pactl) {
        throw 'Owned Linux Pulse audio needs provisioned pulseaudio and pactl programs.'
    }
    $private = [IO.Directory]::CreateTempSubdirectory('mmc-stock-audio-').FullName
    $audio = [pscustomobject]@{ Directory = $private; Pactl = $pactl; Process = $null; Sink = -1
        Server = "unix:$private/native"; Environment = $null }
    try {
        if ($private -cnotmatch '^/[^\s]+$' -or [Text.Encoding]::UTF8.GetByteCount("$private/native") -gt 100 -or
                ([IO.File]::GetUnixFileMode($private) -band 63) -ne 0) {
            throw 'Owned Pulse requires a short private local socket directory.'
        }
        $cookie = Join-Path $private 'cookie'
        $clientConfig = Join-Path $private 'client.conf'
        [IO.File]::WriteAllBytes($cookie, [Security.Cryptography.RandomNumberGenerator]::GetBytes(256))
        [IO.File]::SetUnixFileMode($cookie, [IO.UnixFileMode]::UserRead -bor [IO.UnixFileMode]::UserWrite)
        [IO.File]::WriteAllText($clientConfig, "autospawn = no`n", [Text.UTF8Encoding]::new($false))
        $audio.Environment = @{
            HOME = $private; XDG_RUNTIME_DIR = $private; XDG_CONFIG_HOME = $private; LANG = 'C'
            PULSE_RUNTIME_PATH = $private; PULSE_STATE_PATH = $private
            PULSE_SERVER = $audio.Server; PULSE_COOKIE = $cookie; PULSE_CLIENTCONFIG = $clientConfig
        }
        $info = New-StockProcessInfo $pulse @('-n', '--daemonize=no', '--exit-idle-time=-1', '--use-pid-file=no',
            '--log-target=stderr', '--disallow-exit=yes', '--disallow-module-loading=yes',
            "--load=module-native-protocol-unix socket=$private/native auth-cookie=$cookie auth-cookie-enabled=true",
            '--load=module-null-sink sink_name=mmc_stock sink_properties=device.description=MMCTest rate=48000 channels=2') @{}
        # Do not pass the testkit token or unrelated environment into the audio service.
        $info.Environment.Clear()
        foreach ($key in $audio.Environment.Keys) { $info.Environment[$key] = $audio.Environment[$key] }
        $info.WorkingDirectory = $private
        $audio.Process = [Diagnostics.Process]::Start($info)
        $until = [Diagnostics.Stopwatch]::StartNew()
        while (-not $audio.Process.HasExited -and $until.Elapsed.TotalSeconds -lt 6) {
            $sinks = @()
            try { $sinks = @(Get-StockPulseList $audio 'sinks') } catch { }
            if ($sinks.Count -eq 1 -and $sinks[0].name -ceq 'mmc_stock' -and
                    $sinks[0].driver -ceq 'module-null-sink.c' -and
                    $null -ne $sinks[0].index -and $sinks[0].index -ge 0 -and
                    $sinks[0].mute -is [bool] -and -not $sinks[0].mute) {
                $audio.Sink = [int]$sinks[0].index
                $env:PULSE_SERVER = $audio.Server
                $env:PULSE_COOKIE = $cookie
                $env:PULSE_SINK = 'mmc_stock'
                $env:PULSE_CLIENTCONFIG = $clientConfig
                $env:ALSOFT_DRIVERS = 'pulse'
                return $audio
            }
            Start-Sleep -Milliseconds 80
        }
        throw 'Owned Pulse did not establish its private software playback device.'
    } catch {
        Close-StockPulseAudio $audio
        throw
    }
}
function Test-StockPulseGameStream($Audio) {
    $readyPath = Join-Path $RunDir 'ready.json'
    if (-not (Test-Path -LiteralPath $readyPath -PathType Leaf)) { return $false }
    if ((Get-Item -LiteralPath $readyPath).Length -gt 4096) { throw 'Oversized actual client audio readiness.' }
    $ready = [IO.File]::ReadAllText($readyPath) | ConvertFrom-Json -AsHashtable
    if ($ready.protocol -ne 1 -or $ready.host -cne '127.0.0.1' -or
            $ready.username -cne $Username -or $ready.pid -le 0) { throw 'Invalid actual client audio readiness.' }
    foreach ($stream in @(Get-StockPulseList $Audio 'sink-inputs')) {
        if (Test-StockPulseInput $stream $Audio.Sink ([int]$ready.pid)) {
            Write-Host "[stock-audio] backend=pulse sink=mmc_stock stream=$($stream.index) game-pid=$($ready.pid) mixer=unmuted-uncorked capture=none"
            return $true
        }
    }
    return $false
}
function Invoke-StockJava([string[]]$Arguments) {
    if ($windows) {
        return [ModdedMc.ClientOwnedJob]::Run($java, $Arguments, $root)
    }
    if ($windowManager.HasExited) { throw 'The private window manager exited before Java.' }
    if ($null -ne $pulseAudio -and $pulseAudio.Process.HasExited) { throw 'The owned Pulse device exited before Java.' }
    $process = [Diagnostics.Process]::Start((New-StockProcessInfo $java $Arguments @{}))
    $audioObserved = $null -eq $pulseAudio
    $audioPoll = [Diagnostics.Stopwatch]::StartNew()
    try {
        while (-not $process.WaitForExit(200)) {
            if ($windowManager.HasExited) { throw 'The private window manager exited during Java.' }
            if ($null -ne $pulseAudio -and $pulseAudio.Process.HasExited) {
                throw 'The owned Pulse device exited during Java.'
            }
            if (-not $audioObserved -and $audioPoll.ElapsedMilliseconds -ge 750) {
                $audioObserved = Test-StockPulseGameStream $pulseAudio
                $audioPoll.Restart()
            }
        }
        if ($process.ExitCode -eq 0 -and -not $audioObserved) {
            throw 'Successful stock client did not establish an actual unmuted software mixer stream.'
        }
        return $process.ExitCode
    } finally { Close-StockProcess $process }
}
. (Join-Path $PSScriptRoot 'client-companion-artifact.ps1')
if ($prebuiltBundle) { . (Join-Path $PSScriptRoot 'client-bundle.ps1') }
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
# PowerShell unwraps a single pipeline result to a scalar string. Keep this
# operand an array even with zero or one flag so '+' cannot concatenate argv.
$jitFlag = @(if ($env:MMC_CLIENT_GRADLE_DAEMON -eq '1' -or $env:MMC_CLIENT_FULL_JIT -eq '1') { @() } else { @('-XX:TieredStopAtLevel=1') })
$base = $jitFlag + @('-classpath', $wrapper, 'org.gradle.wrapper.GradleWrapperMain') + $daemonFlag + @(if ($jitFlag.Count -gt 0) { @('-Dorg.gradle.jvmargs=-Xmx2G -XX:TieredStopAtLevel=1', '-Dorg.gradle.vfs.watch=false') } else { @() }) + @('--console=plain') + $offlineGradleArgs
$windowManager = $null
$pulseAudio = $null
try {
    $launchProject = Join-Path $root 'client-testkit'
    if ($prebuiltBundle) {
        # The existing offline preflight has already verified the installed
        # Gradle wrapper/JDK. Reject ambient Gradle/JVM overrides as well.
        $context = Get-CompanionBuildContext $companion $jdk $version $true
        if (-not $context.Cacheable) { throw 'Prebuilt client requires the stock offline Gradle/JDK context without overrides.' }
        $runtime = Get-ClientBundleRuntime $companion $launchProject
        $bundle = Import-ClientBundle $env:MMC_CLIENT_BUNDLE $env:MMC_CLIENT_BUNDLE_SHA256 $env:MMC_CLIENT_COMPANION_COMMIT $env:MMC_CLIENT_TESTKIT_COMMIT $RunDir $runtime
        $launchProject = New-ClientBundleLaunchProject $root $RunDir
        $env:MODDEDMC_TESTKIT_COMPANION_JAR = $bundle.CompanionJar
        $env:MODDEDMC_TESTKIT_PREBUILT_JAR = $bundle.TestkitJar
        $base += @('--no-build-cache','--no-configuration-cache')
        Write-CompanionReceipt (Join-Path $RunDir 'companion-build.json') ([ordered]@{
            schema = 1
            origin = 'prebuilt-bundle'
            checkout_commit = $bundle.Receipt.companion_commit
            input_sha256 = $bundle.Receipt.companion_input_sha256
            jar_sha256 = $bundle.Receipt.companion_sha256
            id = 'moddedmc-companion'
            version = $bundle.Receipt.companion_version
            minecraft = $bundle.Receipt.minecraft
            cacheable_context = $false
        })
        Write-Host "Verified prebuilt stock client bundle SHA-256 $($bundle.Receipt.bundle_sha256)."
    }
    if ($IsLinux) { $windowManager = Start-StockWindowManager }
    if (-not $prebuiltBundle) { $env:MODDEDMC_TESTKIT_COMPANION_JAR = Get-StockCompanionJar }
    if ($headlessAudio) { $pulseAudio = Start-StockPulseAudio }
    exit (Invoke-StockJava ($base + @('-p', $launchProject, 'runClientGameTest')))
} finally {
    Remove-Item Env:MODDEDMC_TESTKIT_TOKEN,Env:MODDEDMC_TESTKIT_COMPANION_JAR,Env:MODDEDMC_TESTKIT_PREBUILT_JAR -ErrorAction SilentlyContinue
    if ($IsLinux) {
        try { Close-StockPulseAudio $pulseAudio } finally { Close-StockProcess $windowManager }
    }
}
