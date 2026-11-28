# Fabric mod JAR -> moddedMC mod: TeaVM (jar + fabric-shim) -> C -> clang object -> linked into the
# fabric-host library, which speaks the stable mod ABI. The server runs this itself the first time
# it sees a .jar in mods/ (result cached in mods/.cache); run it by hand to convert ahead of time.
#   recompiler\build-mod.ps1 -Jar sethome.jar [-OutFile mods\.cache\sethome.dll | -OutDir target\fabric-mods]
param(
    [Parameter(Mandatory)] [string] $Jar,
    [string] $OutFile, # exact output path; wins over OutDir
    [string] $OutDir   # default: target\fabric-mods, as <mod id>.dll
)
$ErrorActionPreference = 'Stop'
$root = Split-Path $PSScriptRoot
if (-not $OutDir) { $OutDir = Join-Path $root 'target\fabric-mods' }
$cache = Join-Path $root 'cache'
$env:JAVA_HOME = Join-Path $cache 'jdk-25.0.5+8'
$env:PATH = "$cache\gradle-9.9.1\bin;$env:JAVA_HOME\bin;$env:USERPROFILE\.cargo\bin;$env:PATH"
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
        # Only wait for another holder; other I/O failures must stop the conversion.
        if (($_.Exception.HResult -band 0xffff) -notin 32, 33) { throw }
        Start-Sleep -Milliseconds 250
    }
}
try {
    Push-Location $shim
    try {
        gradle generateC "-PmodJar=$Jar" --console=plain -q
        if ($LASTEXITCODE) { throw "TeaVM failed ($LASTEXITCODE)" }
    } finally { Pop-Location }
    $id = (Get-Content (Join-Path $shim 'build\mod-id.txt') -Raw).Trim()

    # fabric-host owns the entry point and calls teavm_main once, so TeaVM's main is renamed.
    $obj = Join-Path $shim "build\$id.o"
    clang -O2 -w -include (Join-Path $shim 'src\c\imports.h') '-Dmain=teavm_main' `
        -c (Join-Path $shim 'build\generated\teavm\c\all.c') -o $obj
    if ($LASTEXITCODE) { throw "clang failed ($LASTEXITCODE)" }

    $env:MODDEDMC_TEAVM_OBJ = $obj
    $env:MODDEDMC_MOD_ID = $id
    Push-Location $root
    try {
        cargo build --release -p fabric-host
        if ($LASTEXITCODE) { throw "cargo failed ($LASTEXITCODE)" }
    } finally { Pop-Location }
    if (-not $OutFile) { $OutFile = Join-Path $OutDir "$id.dll" }
    New-Item -ItemType Directory -Force (Split-Path $OutFile) | Out-Null
    Copy-Item (Join-Path $root 'target\release\fabric_host.dll') $OutFile -Force
    Write-Host "built $OutFile ($((Get-Item $OutFile).Length) bytes)"
} finally { $lock.Dispose() }
