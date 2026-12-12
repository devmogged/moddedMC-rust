# rustfmt, strict Clippy and the unit tests for the root workspace. CI runs the full check on every PR;
# locally, check only what you changed (-Changed), so worktrees don't each build all the mods.
#   .wt\build.ps1 -Command powershell -Rest @('-File', 'scripts\check.ps1')
#   .wt\build.ps1 -Command powershell -Rest @('-File', 'scripts\check.ps1', '-Fix')
#   scripts\check.ps1 -Changed [-Base origin/main]          # check changed packages and their dependents
# Merge only when the PR's required Check on GitHub has passed.
param([switch]$Fix, [switch]$Changed, [string]$Base = 'origin/main')
Set-Location (Split-Path $PSScriptRoot -Parent)
# Packages whose owner still has to clean them up. Drop each entry once its issue is closed.
$skip = @(
)

function Get-ChangedPackages {
    $mergeBase = git merge-base HEAD $Base
    if ($LASTEXITCODE -ne 0 -or -not $mergeBase) { throw "No merge base with $Base" }

    # Keep both sides of renames and include staged, unstaged and untracked files.
    $committed = git -c core.quotePath=false diff --name-only --no-renames "$mergeBase...HEAD" --
    if ($LASTEXITCODE -ne 0) { throw 'Could not read committed changes' }
    $staged = git -c core.quotePath=false diff --cached --name-only --no-renames HEAD --
    if ($LASTEXITCODE -ne 0) { throw 'Could not read staged changes' }
    $unstaged = git -c core.quotePath=false diff --name-only --no-renames --
    if ($LASTEXITCODE -ne 0) { throw 'Could not read unstaged changes' }
    $untracked = git -c core.quotePath=false ls-files --others --exclude-standard
    if ($LASTEXITCODE -ne 0) { throw 'Could not read untracked files' }
    $files = @(@($committed) + @($staged) + @($unstaged) + @($untracked) | Where-Object { $_ } | Sort-Object -Unique)
    if ($files.Count -eq 0) { return }

    # Workspace manifests already contain path dependencies. Omit registry
    # packages, whose case-sensitive JSON keys PowerShell 5.1 cannot parse.
    $metadataJson = cargo metadata --no-deps --format-version 1
    if ($LASTEXITCODE -ne 0) { throw 'Could not read Cargo metadata' }
    $metadata = $metadataJson | ConvertFrom-Json -ErrorAction Stop
    $members = @($metadata.packages | Where-Object { $_.id -in $metadata.workspace_members })
    if ($members.Count -eq 0) { throw 'No workspace packages in Cargo metadata' }
    $root = $metadata.workspace_root.Replace('\', '/').TrimEnd('/') + '/'
    $directories = @{}
    foreach ($member in $members) {
        $dir = (Split-Path $member.manifest_path -Parent).Replace('\', '/').TrimEnd('/') + '/'
        if (-not $dir.StartsWith($root, [StringComparison]::OrdinalIgnoreCase)) { throw "Package outside workspace: $dir" }
        $directories[$dir.Substring($root.Length)] = $member
    }
    $prefixes = @($directories.Keys | Sort-Object Length -Descending)
    $reasons = @{}
    foreach ($file in $files) {
        $prefix = $prefixes | Where-Object { $file.StartsWith($_, [StringComparison]::OrdinalIgnoreCase) } | Select-Object -First 1
        if ($null -ne $prefix) {
            $reasons[$directories[$prefix].name] = "changed file: $file"
        } elseif ($file -notmatch '^(docs/|\.github/|\.agents/|tests/)' -and
                  $file -notmatch '^[^/]+\.md$' -and
                  $file -ne 'scripts/check.ps1' -and
                  $file -ne 'LICENSE') {
            # Shared build inputs and unknown paths might affect every crate.
            throw "Shared or unclassified file: $file"
        }
    }

    # Include every kind of declared local dependency, including optional, dev
    # and build dependencies. Repeat until the reverse dependency set is closed.
    $memberPaths = @{}
    foreach ($member in $members) {
        $dir = (Split-Path $member.manifest_path -Parent).Replace('\', '/').TrimEnd('/')
        $memberPaths[$dir] = $member.name
    }
    do {
        $grew = $false
        foreach ($member in $members) {
            if ($reasons.ContainsKey($member.name)) { continue }
            foreach ($dependency in $member.dependencies) {
                if (-not $dependency.path) { continue }
                $dir = $dependency.path.Replace('\', '/').TrimEnd('/')
                if ($memberPaths.ContainsKey($dir) -and $reasons.ContainsKey($memberPaths[$dir])) {
                    $reasons[$member.name] = "depends on $($memberPaths[$dir])"
                    $grew = $true
                    break
                }
            }
        }
    } while ($grew)

    foreach ($name in ($reasons.Keys | Sort-Object)) {
        if ($name -notin $skip) {
            Write-Host "check: selected $name ($($reasons[$name]))"
            $name
        }
    }
}

$fullCheck = -not $Changed
if ($Changed) {
    try {
        $packages = @(Get-ChangedPackages)
        if ($packages.Count -eq 0) { 'check: no relevant changes'; exit 0 }
    } catch {
        Write-Host "check: checking all packages ($($_.Exception.Message))"
        $fullCheck = $true
    }
}
if ($fullCheck) {
    $packages = (cargo metadata --no-deps --format-version 1 | ConvertFrom-Json).packages.name | Where-Object { $_ -notin $skip }
    if ($LASTEXITCODE -ne 0 -or -not $packages) { 'check: Cargo metadata failed'; exit 1 }
    if ($Changed) { Write-Host "check: selected all packages: $($packages -join ', ')" }
}
$selected = foreach ($name in $packages) { '-p'; $name }
if ($Fix) {
    cargo clippy --fix --allow-dirty --allow-staged --all-targets @selected
    cargo fmt @selected
}
cargo fmt --check @selected
if ($LASTEXITCODE) { 'check: rustfmt failed (run with -Fix)'; exit 1 }
cargo clippy --all-targets @selected -- -D warnings
if ($LASTEXITCODE) { 'check: clippy failed'; exit 1 }
$allMeta = (cargo metadata --no-deps --format-version 1 | ConvertFrom-Json).packages
$testPackages = @(foreach ($name in $packages) {
    $pkg = $allMeta | Where-Object { $_.name -eq $name } | Select-Object -First 1
    if ($null -eq $pkg) { continue }
    $dir = Split-Path $pkg.manifest_path -Parent
    $hasTestsDir = (Test-Path (Join-Path $dir 'tests')) -and ((Get-ChildItem -Path (Join-Path $dir 'tests') -Filter '*.rs' -Recurse -ErrorAction SilentlyContinue | Measure-Object).Count -gt 0)
    $hasInlineTests = $false
    if (-not $hasTestsDir -and (Test-Path (Join-Path $dir 'src'))) {
        $hasInlineTests = $null -ne (Get-ChildItem -Path (Join-Path $dir 'src') -Filter '*.rs' -Recurse -ErrorAction SilentlyContinue | Select-String -Pattern '#\[([a-zA-Z0-9_]+::)?test\]' -Quiet)
    }
    if ($hasTestsDir -or $hasInlineTests) { $name }
})
if ($testPackages.Count -gt 0) {
    $testSelected = foreach ($name in $testPackages) { '-p'; $name }
    cargo test --tests @testSelected  # --tests covers lib and bin unit tests and accepts bin-only crates
    if ($LASTEXITCODE) { 'check: tests failed'; exit 1 }
} else {
    Write-Host 'check: no unit/integration tests in selected packages; skipping cargo test'
}
'check: passed'
