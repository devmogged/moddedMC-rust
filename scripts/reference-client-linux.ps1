# Linux-only reference launcher support; no process starts on import.
# The outer harness owns the kernel slot, Xvfb authority and process group.
function Assert-ReferenceLinuxPlainPath([string]$Path, [bool]$Directory) {
    if (-not $Path -or -not [IO.Path]::IsPathFullyQualified($Path) -or
            -not [string]::Equals([IO.Path]::GetFullPath($Path), $Path, [StringComparison]::Ordinal)) {
        throw 'Linux reference inputs require a canonical absolute path.'
    }
    $current = $Path
    while ($current) {
        $item = Get-Item -LiteralPath $current -Force -ErrorAction Stop
        if (($item.Attributes -band [IO.FileAttributes]::ReparsePoint) -or
                ($current -ceq $Path -and $item.PSIsContainer -ne $Directory) -or
                ($current -cne $Path -and -not $item.PSIsContainer)) {
            throw 'Linux reference input is linked or has the wrong file type.'
        }
        if ($current -ceq $Path -and -not $Directory) {
            $stat = $item.PSObject.Properties['UnixStat']
            if ($null -eq $stat -or $null -eq $stat.Value -or
                    [string]$stat.Value.ItemType -cne 'File') {
                throw 'Linux reference input must be a regular file.'
            }
        }
        $current = [IO.Path]::GetDirectoryName($current)
    }
    return $Path
}

function Assert-ReferenceLinuxCachePath([string]$Path, [string]$Cache, [string]$Root) {
    $separator = [IO.Path]::DirectorySeparatorChar
    $full = [IO.Path]::GetFullPath($Path).TrimEnd($separator)
    $prefix = $Cache.TrimEnd($separator) + $separator
    if ($full -cne $Cache -and -not $full.StartsWith($prefix, [StringComparison]::Ordinal)) {
        throw 'Reference client paths must be under the exact checkout cache.'
    }
    $current = $full
    while ($true) {
        $item = Get-Item -LiteralPath $current -Force -ErrorAction SilentlyContinue
        if ($null -ne $item -and ($item.Attributes -band [IO.FileAttributes]::ReparsePoint)) {
            throw 'Reference client cache path contains a reparse point.'
        }
        if ($current -ceq $Root) { break }
        $current = Split-Path $current -Parent
    }
    return $full
}

function Assert-ReferenceLinuxOwner {
    if ($env:MODDEDMC_TESTKIT_OWNED_LINUX -ne '1') {
        throw 'Linux reference clients require the owning moddedmc-harness supervisor.'
    }
    # The Gradle reference bootstrap/build directory is shared. Unlike the
    # stock parallel cohorts, reference launches must retain the single slot.
    if ($env:MMC_CLIENT_SLOTS -and $env:MMC_CLIENT_SLOTS.Trim() -cne '1') {
        throw 'Linux reference clients require the harness single graphical slot.'
    }
    if ($env:MODDEDMC_TESTKIT_OWNED_XVFB -ne '1' -or
            $env:DISPLAY -cnotmatch '^:\d+(\.\d+)?$' -or
            -not $env:XAUTHORITY) {
        throw 'Linux reference clients require the harness-owned authenticated Xvfb display.'
    }
    $authority = Assert-ReferenceLinuxPlainPath $env:XAUTHORITY $false
    if (([IO.File]::GetUnixFileMode($authority) -band 63) -ne 0) {
        throw 'Linux reference clients require the harness-owned authenticated Xvfb display.'
    }
}

function Get-ReferenceLinuxJava([string]$Java) {
    $java = Assert-ReferenceLinuxPlainPath $Java $false
    $bin = Split-Path $java -Parent
    if ((Split-Path $java -Leaf) -cne 'java' -or (Split-Path $bin -Leaf) -cne 'bin') {
        throw 'The reference client needs the explicit native Java 21 JDK.'
    }
    $javac = Assert-ReferenceLinuxPlainPath (Join-Path $bin 'javac') $false
    if (([IO.File]::GetUnixFileMode($java) -band 73) -eq 0 -or
            ([IO.File]::GetUnixFileMode($javac) -band 73) -eq 0) {
        throw 'The reference client needs the executable native Java 21 JDK.'
    }
    return $java
}

function Get-ReferenceOfflineGradleArgs([string]$Project) {
    if ($env:MMC_CLIENT_OFFLINE -ne '1' -or -not $env:GRADLE_USER_HOME) {
        throw 'Linux reference requires an explicitly provisioned offline Gradle user home.'
    }
    $gradleHome = Assert-ReferenceLinuxPlainPath $env:GRADLE_USER_HOME $true
    if ([string]::Equals($gradleHome, (Join-Path $HOME '.gradle'), [StringComparison]::Ordinal)) {
        throw 'Linux reference requires an isolated Gradle user home, not the personal default.'
    }
    $null = Assert-ReferenceLinuxPlainPath (Join-Path $gradleHome 'caches') $true
    foreach ($init in @('init.gradle', 'init.gradle.kts', 'init.d', 'gradle.properties')) {
        if (Get-Item -LiteralPath (Join-Path $gradleHome $init) -Force -ErrorAction SilentlyContinue) {
            throw 'Linux offline reference rejects Gradle initialization or home overrides.'
        }
    }
    foreach ($name in [Environment]::GetEnvironmentVariables().Keys) {
        if ($name.StartsWith('ORG_GRADLE_PROJECT_', [StringComparison]::OrdinalIgnoreCase) -or
                $name -in @('JAVA_TOOL_OPTIONS', 'JDK_JAVA_OPTIONS', '_JAVA_OPTIONS', 'JAVA_OPTS', 'GRADLE_OPTS')) {
            throw 'Linux offline reference rejects ambient Java or Gradle overrides.'
        }
    }
    # Gradle 8.14.3 derives the directory from the MD5 of the exact safe URL
    # as a positive base-36 integer. The wrapper resolves this before --offline.
    # Check the checked-in URL/checksum and the preprovisioned install marker.
    $properties = Assert-ReferenceLinuxPlainPath (Join-Path $Project 'gradle-wrapper.properties') $false
    # Match the complete reviewed properties bytes, not selected key lines:
    # Java Properties accepts other separators, escaped keys and overrides.
    if ((Get-Item -LiteralPath $properties).Length -ne 340 -or
            (Get-FileHash -LiteralPath $properties -Algorithm SHA256).Hash.ToLowerInvariant() -cne
                '05fcb55a155233ee632da57149d1ba3cd39a001701ae00e0c20782fbaf6c378b') {
        throw 'Offline reference wrapper pin changed.'
    }
    $dist = Assert-ReferenceLinuxPlainPath (Join-Path $gradleHome 'wrapper/dists/gradle-8.14.3-bin/cv11ve7ro1n3o1j4so8xd9n66') $true
    $null = Assert-ReferenceLinuxPlainPath (Join-Path $dist 'gradle-8.14.3-bin.zip.ok') $false
    $dirs = @(Get-ChildItem -LiteralPath $dist -Directory -Force)
    if ($dirs.Count -ne 1 -or $dirs[0].Name -cne 'gradle-8.14.3') {
        throw 'Offline reference requires the preprovisioned Gradle 8.14.3 wrapper distribution.'
    }
    # The wrapper itself requires exactly one matching launcher in lib;
    # a missing or ambiguous launcher can discard the .ok marker and fetch.
    $lib = Assert-ReferenceLinuxPlainPath (Join-Path $dirs[0].FullName 'lib') $true
    $launchers = @(Get-ChildItem -LiteralPath $lib -Force | Where-Object { $_.Name -cmatch '^gradle-launcher-.*\.jar$' })
    if ($launchers.Count -ne 1 -or $launchers[0].Name -cne 'gradle-launcher-8.14.3.jar') {
        throw 'Offline reference requires exactly one expected Gradle launcher.'
    }
    $null = Assert-ReferenceLinuxPlainPath $launchers[0].FullName $false
    return @('--gradle-user-home', $gradleHome, '--offline', '-Dorg.gradle.java.installations.auto-download=false', '--no-daemon')
}

function New-ReferenceProcessInfo([string]$Program, [string[]]$Arguments, [hashtable]$Environment) {
    $info = [Diagnostics.ProcessStartInfo]::new($Program)
    $info.UseShellExecute = $false
    $info.WorkingDirectory = $root
    foreach ($argument in $Arguments) { $info.ArgumentList.Add($argument) }
    foreach ($key in $Environment.Keys) { $info.Environment[$key] = $Environment[$key] }
    return $info
}
function Close-ReferenceProcess([Diagnostics.Process]$Process) {
    if ($null -eq $Process) { return }
    try {
        if (-not $Process.HasExited) {
            $Process.Kill()
            if (-not $Process.WaitForExit(1500)) { throw 'An owned graphical process did not exit.' }
        }
    } finally { $Process.Dispose() }
}
function Initialize-ReferenceWindowManagerCheck {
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

        public static bool CanOpenDisplay() {
            var display = XOpenDisplay(IntPtr.Zero);
            if (display == IntPtr.Zero) return false;
            XCloseDisplay(display);
            return true;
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
function Wait-ReferenceAuthenticatedDisplay {
    $until = [Diagnostics.Stopwatch]::StartNew()
    while ($until.Elapsed.TotalSeconds -lt 5) {
        if ([ModdedMc.LinuxWindowManager]::CanOpenDisplay()) { return }
        Start-Sleep -Milliseconds 40
    }
    throw 'Owned Xvfb did not establish an authenticated display before starting Openbox.'
}
function Start-ReferenceWindowManager {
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
        throw 'Linux reference clients need Openbox; provide the isolated tool root or the installed runtime.'
    }
    Initialize-ReferenceWindowManagerCheck
    Wait-ReferenceAuthenticatedDisplay
    $wmEnv.XDG_CONFIG_DIRS = $config
    $info = New-ReferenceProcessInfo $openbox @('--sm-disable', '--config-file', $rc) $wmEnv
    $wm = [Diagnostics.Process]::Start($info)
    try {
        $until = [Diagnostics.Stopwatch]::StartNew()
        while (-not $wm.HasExited -and $until.Elapsed.TotalSeconds -lt 5) {
            if ([ModdedMc.LinuxWindowManager]::HasSupportingWindow()) { return $wm }
            Start-Sleep -Milliseconds 40
        }
        throw 'Owned Openbox did not establish a valid EWMH window manager on the private display.'
    } catch {
        Close-ReferenceProcess $wm
        throw
    }
}

function Invoke-ReferenceLinuxJava([string[]]$Arguments) {
    if ($windowManager.HasExited) { throw 'The private window manager exited before Java.' }
    $process = [Diagnostics.Process]::Start((New-ReferenceProcessInfo $java $Arguments @{}))
    try {
        while (-not $process.WaitForExit(200)) {
            if ($windowManager.HasExited) { throw 'The private window manager exited during Java.' }
        }
        return $process.ExitCode
    } finally { Close-ReferenceProcess $process }
}
