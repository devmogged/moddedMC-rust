# Offline PowerShell 5.1/7 regression: use the real publication and lease paths in
# a temporary directory. Stub Git and compilation, never touch a worker checkout.
$ErrorActionPreference = 'Stop'
$root = Join-Path (Split-Path $PSScriptRoot -Parent) ("run/shared server " + [guid]::NewGuid())
$fixture = @{
    commit = 'a' * 40; pumpkin = 'b' * 40; head = 'a' * 40
    fail = ''; dirty = ''; nestedDirty = $false; top = Join-Path $root '.wt/server-main'
    builds = 0; checkouts = 0; updates = 0
}
$runner = Join-Path $root 'scripts/shared-server.ps1'
$priorTarget = $env:CARGO_TARGET_DIR
$priorIncremental = $env:CARGO_INCREMENTAL
function git {
    $global:LASTEXITCODE = 0
    if ($args[0] -ne '-C') { throw "Unexpected Git arguments: $args" }
    $at, $action = $args[1], $args[2]
    if ($action -eq 'checkout') { $fixture.checkouts++ }
    if ($action -eq 'submodule') { $fixture.updates++ }
    if ($action -eq $fixture.fail) { $global:LASTEXITCODE = 1; return }
    switch ($action) {
        'rev-parse' {
            switch ($args[-1]) {
                '--git-common-dir' { Join-Path $root '.git' }
                '--show-toplevel' { $fixture.top }
                'origin/main' { $fixture.commit }
                'HEAD' { if ((Split-Path $at -Leaf) -eq 'pumpkin') { $fixture.pumpkin } else { $fixture.head } }
                default {
                    if ($args[-1] -like '*:engine/pumpkin') { 'b' * 40 }
                    elseif ($args[-1] -like 'ddd*:api') { 'd' * 40 }
                    elseif ($args[-1] -like '*:*') { 'c' * 40 }
                    else { throw "Unexpected rev-parse: $args" }
                }
            }
        }
        'status' {
            if ($args -notcontains '--ignore-submodules=none') { throw 'Nested dirty files are hidden' }
            if ($fixture.dirty) { $fixture.dirty }
            if ($fixture.nestedDirty -and $fixture.updates) { ' M engine/pumpkin' }
        }
        'fetch' {}
        'checkout' {}
        'submodule' {}
        default { throw "Unexpected Git action: $action" }
    }
}
function powershell {
    $fixture.builds++
    $pack = Join-Path $env:CARGO_TARGET_DIR 'pack'
    New-Item -ItemType Directory -Path $pack -Force | Out-Null
    foreach ($file in 'pack-dev.exe', 'moddedmc-bot.exe') { Set-Content -LiteralPath (Join-Path $pack $file) -Value $file }
    $global:LASTEXITCODE = 0
}
function rustc { 'rustc fixture' }
function Assert-Rejected([string]$pattern, [switch]$KeyOnly) {
    $before = $fixture.builds
    try {
        & $runner -KeyOnly:$KeyOnly | Out-Null
        throw 'Incorrectly accepted invalid checkout or build'
    } catch {
        if ($_.Exception.Message -notmatch $pattern) { throw }
    }
    if ($before -ne $fixture.builds) { throw "Invoked build for $pattern" }
    Write-Host "Rejected $pattern"
}
try {
    New-Item -ItemType Directory -Path (Split-Path $runner), (Join-Path $root '.git'),
        (Join-Path $fixture.top 'engine/pumpkin') -Force | Out-Null
    Copy-Item -LiteralPath (Join-Path $PSScriptRoot 'shared-server.ps1') -Destination $runner
    $fixture.fail = 'fetch'
    Assert-Rejected 'git fetch failed' -KeyOnly
    $fixture.fail = 'worktree'
    Remove-Item -LiteralPath $fixture.top -Recurse -Force
    Assert-Rejected 'git worktree failed'
    New-Item -ItemType Directory -Path (Join-Path $fixture.top 'engine/pumpkin') -Force | Out-Null
    $fixture.fail = ''
    $fixture.top = $root
    Assert-Rejected 'not the shared server worktree'
    $fixture.top = Join-Path $root '.wt/server-main'
    $fixture.dirty = ' M engine/Cargo.lock'
    Assert-Rejected 'dirty'
    if ($fixture.checkouts -or $fixture.updates) { throw 'Touched an unowned or dirty worktree' }
    $fixture.dirty = ''
    $fixture.fail = 'checkout'
    Assert-Rejected 'git checkout failed'
    if ($fixture.updates) { throw 'Updated a submodule after checkout failed' }
    $fixture.fail = ''
    $fixture.head = 'd' * 40
    Assert-Rejected 'wrong server revision'
    $fixture.head = $fixture.commit
    $fixture.fail = 'submodule'
    Assert-Rejected 'git submodule failed'
    $fixture.fail = ''
    $fixture.pumpkin = 'e' * 40
    Assert-Rejected 'wrong Pumpkin revision'
    $fixture.pumpkin = 'b' * 40
    $fixture.nestedDirty = $true
    $fixture.updates = 0
    Assert-Rejected 'dirty'
    $fixture.nestedDirty = $false
    $key = & $runner -KeyOnly
    if ($key.built -or (Test-Path $key.path)) { throw 'Published an invalid build' }
    $path = & $runner
    if ($path -ne $key.path -or !(& $runner -KeyOnly).built) { throw 'Missing valid build' }
    $fixture.commit = 'f' * 40
    if ((& $runner) -ne $path -or $fixture.builds -ne 1) { throw 'Failed to reuse unchanged build inputs' }
    Write-Host 'Verified a fresh build and reuse across a mod-only commit'
    $lease = Join-Path $path 'lease'
    Remove-Item -LiteralPath $lease
    $bot = Join-Path $path 'moddedmc-bot.exe'
    Set-Content -LiteralPath $bot -Value 'stale'
    if ((& $runner -KeyOnly).built) { throw 'Preflight trusted stale bot' }
    Assert-Rejected 'invalid shared server'
    Remove-Item -LiteralPath $bot
    Assert-Rejected 'invalid shared server'
    Set-Content -LiteralPath $bot -Value 'moddedmc-bot.exe'
    $manifest = Join-Path $path 'manifest.json'
    $data = Get-Content -LiteralPath $manifest -Raw | ConvertFrom-Json
    $data.commit = 'd' * 40
    $data | ConvertTo-Json -Depth 5 | Set-Content -LiteralPath $manifest
    Assert-Rejected 'invalid shared server'
    $data.commit = 'a' * 40
    $data.inputs.api = 'd' * 40
    $data | ConvertTo-Json -Depth 5 | Set-Content -LiteralPath $manifest
    Assert-Rejected 'invalid shared server'
    Set-Content -LiteralPath $manifest -Value '{'
    Assert-Rejected 'invalid shared server'
    if (Test-Path -LiteralPath $lease) { throw 'Refreshed lease on a rejected build' }
    Write-Host 'Shared server provenance checks passed'
} finally {
    $env:CARGO_TARGET_DIR = $priorTarget
    $env:CARGO_INCREMENTAL = $priorIncremental
    if (Test-Path -LiteralPath $root) { Remove-Item -LiteralPath $root -Recurse -Force }
}
