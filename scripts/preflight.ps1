# Worker preflight: run before building or testing in any checkout.
#   scripts\preflight.ps1                 report only
#   scripts\preflight.ps1 -Build          also block when a build would be wrong or would fail
#   scripts\preflight.ps1 -Client         also block when the real-client harness cannot run here
#   scripts\preflight.ps1 -RequireClean   also block on tracked changes
#   add -Json for a machine-readable result
# Prints the checkout, its base against origin/main, the engine pin, the shared server identity,
# tools, disk and client capability. Exit 0 is READY; exit 2 is BLOCKED, with one fix per blocker.
# It only reads: it never resets, stashes, checks out or deletes anything.
param([switch] $Build, [switch] $Client, [switch] $RequireClean, [switch] $Json)
# Continue: native tools write normal output to stderr, which Windows PowerShell turns into errors.
$ErrorActionPreference = 'Continue'
$root = (git -C $PSScriptRoot rev-parse --show-toplevel).Trim()
$common = (git -C $root rev-parse --path-format=absolute --git-common-dir).Trim()
$repo = Split-Path $common -Parent
$blockers = [System.Collections.Generic.List[string]]::new()
$notes = [System.Collections.Generic.List[string]]::new()
function Block([string] $problem, [string] $fix) { $blockers.Add("$problem -> $fix") }

git -C $root fetch -q origin 2>$null
$branch = (git -C $root branch --show-current).Trim()
$head = (git -C $root rev-parse HEAD).Trim()
$status = @(git -C $root status --porcelain --ignore-submodules=dirty)
$tracked = @($status | Where-Object { $_ -notmatch '^\?\?' }).Count
$untracked = @($status | Where-Object { $_ -match '^\?\?' }).Count
$behind = [int](git -C $root rev-list --count 'HEAD..origin/main')
$ahead = [int](git -C $root rev-list --count 'origin/main..HEAD')
if ($tracked -and $RequireClean) {
    Block "$tracked tracked file(s) changed" 'commit them on your branch, or start a fresh worktree from origin/main; never reset or stash a checkout you do not own'
}
if ($behind -gt 200) {
    $notes.Add("$behind commits behind origin/main: start new work from a fresh worktree on origin/main")
}

$pin = (git -C $root rev-parse 'HEAD:engine/pumpkin').Trim()
$engineHead = ''
if (Test-Path -LiteralPath (Join-Path $root 'engine\pumpkin\.git')) {
    $engineHead = (git -C (Join-Path $root 'engine\pumpkin') rev-parse HEAD 2>$null)
}
if ($Build -and $engineHead -ne $pin) {
    $have = if ($engineHead) { $engineHead.Substring(0, 10) } else { 'nothing' }
    Block "engine/pumpkin is at $have but HEAD pins $($pin.Substring(0, 10))" 'git submodule update --init engine/pumpkin (or commit your engine bump)'
}

$channel = ((Get-Content -LiteralPath (Join-Path $root 'rust-toolchain.toml')) -match '^channel' -replace '.*"(.+)".*', '$1')
$rustc = ''
Push-Location $root
try { $rustc = (& rustc --version 2>$null) } catch {} finally { Pop-Location }
if ($Build -and $rustc -notmatch [regex]::Escape($channel)) {
    Block "rustc is '$rustc', the repo pins $channel" "rustup toolchain install $channel"
}
$tools = [ordered]@{}
foreach ($tool in 'git', 'cargo', 'node', 'gh') {
    $tools[$tool] = [bool](Get-Command $tool -ErrorAction SilentlyContinue)
    if ($Build -and -not $tools[$tool] -and $tool -in 'git', 'cargo') { Block "$tool is not on PATH" "install $tool" }
}

$server = & (Join-Path $PSScriptRoot 'shared-server.ps1') -KeyOnly
$touchesEngine = [bool](git -C $root diff --name-only 'origin/main...HEAD' -- engine api Cargo.toml rust-toolchain.toml)
if ($touchesEngine) { $notes.Add('this branch changes the engine or SDK: build your own server, not the shared one') }

$target = if ($env:CARGO_TARGET_DIR) { $env:CARGO_TARGET_DIR } else { $root }
$drive = Get-PSDrive -Name ((Resolve-Path -LiteralPath $root).Drive.Name)
$freeGb = [math]::Round($drive.Free / 1GB, 1)
if ($Build -and $freeGb -lt 20) { Block "$freeGb GB free on $($drive.Name):" 'free space (see the disk-usage notes); never delete another worker''s cache' }
if ($Build -and (Test-Path -LiteralPath (Join-Path $repo '.wt\BUILD-HOLD'))) {
    Block 'a disk hold is active' 'continue source work until the coordinator lifts .wt\BUILD-HOLD'
}

function Get-WorkerPreflightJava([string]$Repo, $JavaHome, [bool]$Linux) {
    $javaPath = if ($Linux) { 'bin/java' } else { 'bin\java.exe' }
    $jdk = Join-Path $Repo 'cache\jdk-25.0.5+8'
    if (-not (Test-Path -LiteralPath (Join-Path $jdk $javaPath))) { $jdk = $JavaHome }
    $executable = $null
    if ($jdk -and (Test-Path -LiteralPath (Join-Path $jdk $javaPath))) {
        $executable = Join-Path $jdk $javaPath
    }
    return [pscustomobject]@{ Home = $jdk; Executable = $executable }
}

function Get-WorkerPreflightSlotBusy([bool]$Linux, $PublicRoot) {
    # Linux harness slots are authoritative kernel locks, not a Windows
    # FileShare probe. Do not open or infer availability of shared Linux paths.
    if ($Linux) { return $null }
    $slotBusy = $false
    $slotPath = Join-Path $PublicRoot 'moddedmc-harness-client-slot.lock'
    if (Test-Path -LiteralPath $slotPath) {
        try { ([IO.File]::Open($slotPath, 'Open', 'ReadWrite', 'None')).Dispose() } catch { $slotBusy = $true }
    }
    return $slotBusy
}

$linux = [bool]$IsLinux
$javaSelection = Get-WorkerPreflightJava $repo $env:JAVA_HOME $linux
$jdk = $javaSelection.Home
$java25 = $false
if ($javaSelection.Executable) {
    $version = (& ($javaSelection.Executable) -version 2>&1 | Out-String)
    $java25 = $version -match 'version "25(?:\.|")'
}
$slotBusy = Get-WorkerPreflightSlotBusy $linux $env:PUBLIC
if ($Client -and -not $java25) { Block 'no Java 25 JDK' "put one at $jdk or set JAVA_HOME" }
if ($Client -and $linux) {
    Block 'Linux graphical readiness is not checked by this report' 'use the owning harness to qualify its slot, authenticated display and pinned offline runtime'
}
if ($Client -and $slotBusy) { $notes.Add('the graphical slot is in use: the harness will queue for it') }

$result = [ordered]@{
    status = if ($blockers.Count) { 'BLOCKED' } else { 'READY' }
    checkout = $root
    branch = $branch
    head = $head
    changes = [ordered]@{ tracked = $tracked; untracked = $untracked }
    origin_main = [ordered]@{ behind = $behind; ahead = $ahead }
    engine = [ordered]@{ pinned = $pin; checked_out = $engineHead }
    toolchain = [ordered]@{ pinned = $channel; rustc = $rustc }
    tools = $tools
    shared_server = [ordered]@{ key = $server.key; commit = $server.commit; built = $server.built; path = $server.path; usable = -not $touchesEngine }
    disk = [ordered]@{ drive = "$($drive.Name):"; free_gb = $freeGb; target = $target }
    client = [ordered]@{ java25 = $java25; slot_busy = $slotBusy }
    blockers = $blockers
    notes = $notes
}
if ($Json) {
    $result | ConvertTo-Json -Depth 4
} else {
    $short = { param($s) if ($s) { $s.Substring(0, [Math]::Min(10, $s.Length)) } else { '-' } }
    "$($result.status)  $root"
    "  branch     $(if ($branch) { $branch } else { '(detached)' }) at $(& $short $head); $behind behind / $ahead ahead of origin/main; $tracked tracked + $untracked untracked changes"
    "  engine     pinned $(& $short $pin), checked out $(& $short $engineHead)"
    "  toolchain  $channel pinned; $rustc"
    "  tools      $(($tools.GetEnumerator() | ForEach-Object { "$($_.Key)=$(if ($_.Value) { 'ok' } else { 'missing' })" }) -join ' ')"
    "  server     main $(& $short $server.commit) key $($server.key) $(if ($server.built) { "built at $($server.path)" } else { 'not built yet' })"
    "  disk       $freeGb GB free on $($drive.Name):"
    "  client     java25=$java25 slot=$(if ($null -eq $slotBusy) { 'not checked' } elseif ($slotBusy) { 'busy' } else { 'free' })"
    foreach ($b in $blockers) { "  BLOCKED    $b" }
    foreach ($n in $notes) { "  note       $n" }
}
if ($blockers.Count) { exit 2 }
