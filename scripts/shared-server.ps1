# Shared prebuilt pack server and bot for parallel workers, so nobody compiles the engine just to
# run scenarios against main.
#   $srv = & scripts\shared-server.ps1            build or reuse origin/main's server, print its folder
#   scripts\shared-server.ps1 -KeyOnly            print origin/main's build identity without building
#   scripts\scenario.ps1 ... -Exe "$srv\pack-dev.exe" -BotExe "$srv\moddedmc-bot.exe"
#
# The folder holds manifest.json: the frozen commit, every build input tree and both binaries'
# SHA-256. Cite it in a test receipt; it says exactly which build a scenario ran.
#
# The key covers every input the engine workspace builds from: engine/ (Pumpkin gitlink, host,
# Cargo.lock), api/ (the engine consumes ../api), the root Cargo.toml (api inherits its package
# settings) and rust-toolchain.toml, plus the profile. Keying on engine/ alone let main commits
# with different SDKs share one build.
#
# Publication is atomic: the build is staged, hashed, then renamed into place, so a cancelled build
# never leaves a folder that looks valid. Only folders with a manifest count. Each use refreshes a
# lease; pruning keeps the three newest plus anything leased in the last 6 hours, and never removes
# a folder Windows refuses to rename because a server still runs from it.
#
# State lives beside the shared clone (<repo>\.wt\server, .wt\server-main, .wt\targets\server).
# When <repo>\.wt\build.ps1 exists (the local build-slot gate) the build runs through it.
# Branches that change engine/, api/ or the host build their own server instead.
param([switch] $KeyOnly)
$ErrorActionPreference = 'Stop'
# Windows PowerShell does not throw on a failed native command, even with
# ErrorActionPreference=Stop. Never use a stale ref after a failed fetch.
function Invoke-ServerGit([string] $at, [string[]] $arguments) {
    $result = git -C $at @arguments
    if ($LASTEXITCODE) { throw "git $($arguments[0]) failed in $at ($LASTEXITCODE)" }
    return $result
}
$common = (Invoke-ServerGit $PSScriptRoot @('rev-parse', '--path-format=absolute', '--git-common-dir')).Trim()
$repo = Split-Path $common -Parent
$wt = Join-Path $repo '.wt\server-main'
$out = Join-Path $repo '.wt\server'
$gate = Join-Path $repo '.wt\build.ps1'
$buildProfile = 'pack'
$leaseHours = 6

Invoke-ServerGit $repo @('fetch', '-q', 'origin') | Out-Host
$commit = (Invoke-ServerGit $repo @('rev-parse', 'origin/main')).Trim()
$inputs = [ordered]@{}
foreach ($path in 'engine', 'api', 'Cargo.toml', 'rust-toolchain.toml') {
    $inputs[$path] = (Invoke-ServerGit $repo @('rev-parse', "${commit}:$path")).Trim()
}
$inputs['profile'] = $buildProfile
$text = ($inputs.GetEnumerator() | ForEach-Object { "$($_.Key)=$($_.Value)" }) -join "`n"
$sha = [System.Security.Cryptography.SHA256]::Create()
$key = (-join ($sha.ComputeHash([Text.Encoding]::UTF8.GetBytes($text)) | ForEach-Object { $_.ToString('x2') })).Substring(0, 16)
$dir = Join-Path $out $key

# A failed or redirected checkout must not write into a different worktree.
# Override the project's submodule.ignore=dirty setting for build inputs.
function Assert-CleanServerWorktree {
    $top = Invoke-ServerGit $wt @('rev-parse', '--show-toplevel')
    $shared = Invoke-ServerGit $wt @('rev-parse', '--path-format=absolute', '--git-common-dir')
    if ([IO.Path]::GetFullPath($top) -ne [IO.Path]::GetFullPath($wt) -or
        [IO.Path]::GetFullPath($shared) -ne [IO.Path]::GetFullPath($common)) {
        throw "$wt is not the shared server worktree"
    }
    $changes = @(Invoke-ServerGit $wt @('status', '--porcelain', '--ignore-submodules=none'))
    if ($changes.Count) {
        throw "Dirty shared server worktree: $wt ($($changes[0])). Preserve the changes and have its owner resolve them."
    }
}

function Test-ServerBuild([string] $path) {
    try {
        $manifest = Get-Content -LiteralPath (Join-Path $path 'manifest.json') -Raw | ConvertFrom-Json
        if ($key -cne $manifest.key -or $manifest.commit -isnot [string] -or
            $manifest.commit -cnotmatch '^[0-9a-f]{40}$') { return $false }
        # Mod-only commits intentionally share a key. Compare all inputs, not
        # just the tip, and verify the actual files before refreshing a lease.
        foreach ($entry in $inputs.GetEnumerator()) {
            if ($entry.Value -cne $manifest.inputs.($entry.Key)) { return $false }
            if ($manifest.commit -cne $commit -and $entry.Key -ne 'profile') {
                $object = Invoke-ServerGit $repo @('rev-parse', "$($manifest.commit):$($entry.Key)")
                if ($entry.Value -cne $object) { return $false }
            }
        }
        foreach ($file in 'pack-dev.exe', 'moddedmc-bot.exe') {
            $binary = Get-Item -LiteralPath (Join-Path $path $file)
            if (!$binary.Length -or ($binary.Attributes -band [IO.FileAttributes]::ReparsePoint)) { return $false }
            $digest = (Get-FileHash -LiteralPath $binary.FullName -Algorithm SHA256).Hash
            if ($digest -ne $manifest.binaries.$file) { return $false }
        }
        return $true
    } catch { return $false }
}

if ($KeyOnly) {
    return [pscustomobject]@{ key = $key; commit = $commit; inputs = $inputs; path = $dir; built = (Test-ServerBuild $dir) }
}
if (Test-Path -LiteralPath (Join-Path $repo '.wt\BUILD-HOLD')) { throw 'Disk hold active. Continue source work.' }

function Use-Build([string] $path) {
    if (!(Test-ServerBuild $path)) { throw "Invalid shared server manifest or binaries in $path; refusing to lease" }
    Set-Content -LiteralPath (Join-Path $path 'lease') -Value (Get-Date).ToUniversalTime().ToString('o')
    return $path
}
if (Test-Path (Join-Path $dir 'manifest.json')) { return Use-Build $dir }

$lock = [System.Threading.Mutex]::new($false, 'Global\mmc-server-build')
try { [void]$lock.WaitOne() } catch [System.Threading.AbandonedMutexException] {}
try {
    if (Test-Path (Join-Path $dir 'manifest.json')) { return Use-Build $dir }
    if (!(Test-Path -LiteralPath $wt)) {
        Invoke-ServerGit $repo @('worktree', 'add', '--detach', $wt, $commit) | Out-Host
    }
    Assert-CleanServerWorktree
    # Freeze the checkout before touching its nested repository. A successful
    # submodule command alone does not guarantee the requested pin was used.
    Invoke-ServerGit $wt @('checkout', '-q', '--detach', $commit) | Out-Host
    if ($commit -cne (Invoke-ServerGit $wt @('rev-parse', 'HEAD'))) { throw "Wrong server revision in $wt" }
    Invoke-ServerGit $wt @('submodule', 'update', '--init', 'engine/pumpkin') | Out-Host
    $pin = Invoke-ServerGit $repo @('rev-parse', "${commit}:engine/pumpkin")
    $engineHead = Invoke-ServerGit (Join-Path $wt 'engine/pumpkin') @('rev-parse', 'HEAD')
    if ($pin -cne $engineHead) { throw "Wrong Pumpkin revision in $wt (expected $pin, found $engineHead)" }
    Assert-CleanServerWorktree
    $env:CARGO_TARGET_DIR = Join-Path $repo '.wt\targets\server'
    Remove-Item Env:CARGO_INCREMENTAL -ErrorAction SilentlyContinue
    # The engine's build script needs the vanilla server jar (ignored cache/ in the shared clone).
    $jar = Join-Path $repo 'cache\mc-26.4.1\server.jar'
    if (Test-Path $jar) { $env:PUMPKIN_MINECRAFT_SERVER_JAR = $jar }
    $engine = @('powershell', '-NoProfile', '-ExecutionPolicy', 'Bypass', '-File', (Join-Path $wt 'scripts\engine.ps1'), 'build', '-Profile', $buildProfile)
    # Cargo writes progress to stderr; with Stop, a caller's redirection turns that into a throw.
    $ErrorActionPreference = 'Continue'
    if (Test-Path -LiteralPath $gate) {
        # Callers wait for this shared build, so it waits for a slot instead of giving up.
        $env:MMC_BUILD_WAIT = 'block'
        & $gate @engine 2>&1 | Out-Host
    } else {
        & $engine[0] $engine[1..($engine.Count - 1)] 2>&1 | Out-Host
    }
    $code = $LASTEXITCODE
    $ErrorActionPreference = 'Stop'
    if ($code) { throw "server build failed ($code)" }

    $stage = Join-Path $out ".stage-$key-$PID"
    if (Test-Path $stage) { Remove-Item -Recurse -Force $stage }
    New-Item -ItemType Directory -Force $stage | Out-Null
    $hashes = [ordered]@{}
    foreach ($f in 'pack-dev.exe', 'moddedmc-bot.exe') {
        Copy-Item (Join-Path $env:CARGO_TARGET_DIR "$buildProfile\$f") $stage
        $hashes[$f] = (Get-FileHash -Algorithm SHA256 (Join-Path $stage $f)).Hash.ToLowerInvariant()
    }
    [ordered]@{
        key = $key
        commit = $commit
        inputs = $inputs
        rustc = (& rustc --version)
        binaries = $hashes
        built = (Get-Date).ToUniversalTime().ToString('o')
    } | ConvertTo-Json -Depth 4 | Set-Content -LiteralPath (Join-Path $stage 'manifest.json') -Encoding utf8
    if (Test-Path $dir) { Remove-Item -Recurse -Force $dir }
    Rename-Item -LiteralPath $stage -NewName $key

    $cutoff = (Get-Date).AddHours(-$leaseHours)
    Get-ChildItem $out -Directory | Where-Object { $_.Name -notlike '.stage-*' -or $_.LastWriteTime -lt $cutoff } |
        Sort-Object LastWriteTime -Descending | Select-Object -Skip 3 | ForEach-Object {
            $lease = Join-Path $_.FullName 'lease'
            if ((Test-Path $lease) -and (Get-Item $lease).LastWriteTime -gt $cutoff) { return }
            $trash = ".trash-$($_.Name)-$PID"
            # Renaming fails while a running server holds an exe open, so a build in use is never half deleted.
            try { Rename-Item -LiteralPath $_.FullName -NewName $trash -ErrorAction Stop } catch { return }
            Remove-Item -Recurse -Force (Join-Path $out $trash) -ErrorAction SilentlyContinue
        }
    return Use-Build $dir
} finally { $lock.ReleaseMutex(); $lock.Dispose() }
