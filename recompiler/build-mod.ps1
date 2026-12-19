# Fabric mod JAR -> moddedMC mod: TeaVM (jar + fabric-shim) -> C -> clang object -> linked into the
# fabric-host library, which speaks the stable mod ABI. The server runs this itself the first time
# it sees a .jar in mods/ (result cached in mods/.cache); run it by hand to convert ahead of time.
#   recompiler\build-mod.ps1 -Jar sethome.jar [-OutFile mods\.cache\sethome.dll | -OutDir target\fabric-mods]
# Runs on Windows PowerShell 5.1 and on PowerShell 7 (pwsh) on Linux and macOS.
param(
    [Parameter(Mandatory)] [string] $Jar,
    [string] $OutFile, # exact output path; wins over OutDir
    [string] $OutDir   # default: target\fabric-mods, as <mod id>.dll
)
$ErrorActionPreference = 'Stop'
$root = Split-Path $PSScriptRoot
if (-not $OutDir) { $OutDir = Join-Path (Join-Path $root 'target') 'fabric-mods' }
$cache = Join-Path $root 'cache'
$onWindows = [Environment]::OSVersion.Platform -eq 'Win32NT'
# The fabric-host library's file name on this platform.
$library = if ($onWindows) { 'fabric_host.dll' } elseif ($IsMacOS) { 'libfabric_host.dylib' } else { 'libfabric_host.so' }
$jdk = Join-Path $cache 'jdk-25.0.5+8'
if (Test-Path $jdk) { $env:JAVA_HOME = $jdk }
$bins = @((Join-Path (Join-Path $cache 'gradle-9.9.1') 'bin'), (Join-Path ([Environment]::GetFolderPath('UserProfile')) (Join-Path '.cargo' 'bin')))
if ($env:JAVA_HOME) { $bins = @(Join-Path $env:JAVA_HOME 'bin') + $bins }
$env:PATH = ($bins + $env:PATH) -join [IO.Path]::PathSeparator
$Jar = (Resolve-Path $Jar).Path
$shim = Join-Path $PSScriptRoot 'fabric-shim'

# The shim output and fabric-host library are shared by all conversions in this checkout.
# Keep the lock file in place: closing the exclusive handle releases it even on process exit.
$lockDir = Join-Path $root 'target'
New-Item -ItemType Directory -Force $lockDir | Out-Null
$lockPath = Join-Path $lockDir 'fabric-conversion.lock'
$lock = $null
while (-not $lock) {
    try {
        $lock = [IO.File]::Open($lockPath, 'OpenOrCreate', 'ReadWrite', 'None')
    } catch [IO.IOException] {
        # Only wait for another holder (Windows sharing or lock violation, Unix EWOULDBLOCK);
        # other I/O failures must stop the conversion.
        if (($_.Exception.HResult -band 0xffff) -notin 32, 33, 11, 35) { throw }
        Start-Sleep -Milliseconds 250
    }
}
try {
    Push-Location $shim
    try {
        gradle generateC "-PmodJar=$Jar" --console=plain -q
        if ($LASTEXITCODE) { throw "TeaVM failed ($LASTEXITCODE)" }
    } finally { Pop-Location }
    $id = (Get-Content ([IO.Path]::Combine($shim, 'build', 'mod-id.txt')) -Raw).Trim()
    # The id names the object and DLL, so it must stay one plain file name.
    if ($id -cnotmatch '^[a-z][a-z0-9_-]{1,63}$') { throw "invalid mod id '$id'" }

    # fabric-host owns the entry point and calls teavm_main once, so TeaVM's main is renamed.
    $build = Join-Path $shim 'build'
    $obj = Join-Path $build "$id.o"
    $imports = [IO.Path]::Combine($shim, 'src', 'c', 'imports.h')
    $generated = [IO.Path]::Combine($build, 'generated', 'teavm', 'c', 'all.c')
    $pic = if ($onWindows) { @() } else { @('-fPIC') }
    clang -O2 -w @pic -include $imports '-Dmain=teavm_main' -c $generated -o $obj
    if ($LASTEXITCODE) { throw "clang failed ($LASTEXITCODE)" }

    $env:MODDEDMC_TEAVM_OBJ = $obj
    $env:MODDEDMC_MOD_ID = $id
    Push-Location $root
    try {
        $libraries = @(cargo build --release -p fabric-host --message-format=json-render-diagnostics | ForEach-Object {
            $message = ConvertFrom-Json -InputObject $_
            if ($message.reason -eq 'compiler-artifact' -and
                $message.target.name -eq 'fabric_host' -and
                $message.target.crate_types -contains 'cdylib') {
                $message.filenames | Where-Object { [IO.Path]::GetFileName($_) -eq $library }
            }
        })
        if ($LASTEXITCODE) { throw "cargo failed ($LASTEXITCODE)" }
        if ($libraries.Count -ne 1) { throw "Cargo did not report exactly one $library" }
    } finally { Pop-Location }
    if (-not $OutFile) { $OutFile = Join-Path $OutDir ($id + [IO.Path]::GetExtension($library)) }
    New-Item -ItemType Directory -Force (Split-Path $OutFile) | Out-Null
    # The server treats any file at the cache path as a finished conversion, so it appears whole.
    $OutFile = [IO.Path]::GetFullPath($OutFile)
    $partial = "$OutFile.$PID.partial"
    Copy-Item -LiteralPath $libraries[0] -Destination $partial -Force
    if (Test-Path -LiteralPath $OutFile) {
        [IO.File]::Replace($partial, $OutFile, [NullString]::Value)
    } else {
        [IO.File]::Move($partial, $OutFile)
    }
    Write-Host "built $OutFile ($((Get-Item $OutFile).Length) bytes)"
} finally { $lock.Dispose() }
