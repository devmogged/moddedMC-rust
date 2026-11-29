# The merge gate for the root workspace, since there is no CI: rustfmt, strict Clippy and the unit tests.
#   .wt\build.ps1 powershell -File scripts\check.ps1         # from a worktree, through the build slots
#   .wt\build.ps1 powershell -File scripts\check.ps1 -Fix    # apply rustfmt and Clippy's machine fixes first
# Run it on the branch rebased onto origin/main, and merge only when it prints "check: passed".
param([switch]$Fix)
Set-Location (Split-Path $PSScriptRoot -Parent)
# Packages whose owner still has to clean them up. Drop each entry once its issue is closed.
$skip = @(
    'saints-dragons' # devmogged/moddedMC-rust#179
)
$packages = (cargo metadata --no-deps --format-version 1 | ConvertFrom-Json).packages.name | Where-Object { $_ -notin $skip }
$selected = foreach ($name in $packages) { '-p'; $name }
if ($Fix) {
    cargo clippy --fix --allow-dirty --allow-staged --all-targets @selected
    cargo fmt @selected
}
cargo fmt --check @selected
if ($LASTEXITCODE) { 'check: rustfmt failed (run with -Fix)'; exit 1 }
cargo clippy --all-targets @selected -- -D warnings
if ($LASTEXITCODE) { 'check: clippy failed'; exit 1 }
cargo test @selected
if ($LASTEXITCODE) { 'check: tests failed'; exit 1 }
'check: passed'
