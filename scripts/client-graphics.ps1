# Run only with the isolated display and process group created by the client harness.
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
        $openbox = (Get-Command openbox -CommandType Application -ErrorAction SilentlyContinue).Source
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
function Invoke-StockJava([string[]]$Arguments) {
    if ($windows) {
        return [ModdedMc.ClientOwnedJob]::Run($java, $Arguments, $root)
    }
    if ($windowManager.HasExited) { throw 'The private window manager exited before Java.' }
    $process = [Diagnostics.Process]::Start((New-StockProcessInfo $java $Arguments @{}))
    try {
        while (-not $process.WaitForExit(200)) {
            if ($windowManager.HasExited) { throw 'The private window manager exited during Java.' }
        }
        return $process.ExitCode
    } finally { Close-StockProcess $process }
}
