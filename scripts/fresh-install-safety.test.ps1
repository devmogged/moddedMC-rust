$ErrorActionPreference = 'Stop'
. (Join-Path $PSScriptRoot 'fresh-install-safety.ps1')

$profile = Join-Path ([IO.Path]::GetTempPath()) 'WDAGUtilityAccount'
$local = Join-Path (Join-Path $profile 'AppData') 'Local'
$baseline = @{
    Windows = $true; VirtualMachine = $true; UserName = 'WDAGUtilityAccount'; GitHubActions = $false; RunnerEnvironment = ''
    Profile = $profile; ExpectedProfile = $profile; LocalData = $local; EnvironmentLocalData = $local
    HasDefaultRoute = $false; HasActiveAdapter = $false; ExistingAppData = $false; ExistingBackup = $false; ExistingInstall = $false
}
Assert-FreshInstallProfile @baseline

function Test-Denied([hashtable] $changes, [string] $message) {
    $opts = $baseline.Clone()
    foreach ($key in $changes.Keys) { $opts[$key] = $changes[$key] }
    try { Assert-FreshInstallProfile @opts }
    catch {
        if ($_.Exception.Message -notlike "*$message*") { throw }
        return
    }
    throw "Expected refusal: $message"
}

Test-Denied @{ Windows = $false } 'Windows environment'
Test-Denied @{ VirtualMachine = $false } 'Only a disposable'
Test-Denied @{ UserName = 'ordinary' } 'Only a disposable'
Test-Denied @{ UserName = 'runneradmin'; GitHubActions = $true; RunnerEnvironment = 'self-hosted' } 'Only a disposable'
Test-Denied @{ GitHubActions = $true; RunnerEnvironment = 'github-hosted'; UserName = 'ordinary' } 'Only a disposable'
Test-Denied @{ HasDefaultRoute = $true } 'Disconnect'
Test-Denied @{ HasActiveAdapter = $true } 'Disconnect'
Test-Denied @{ ExpectedProfile = (Join-Path ([IO.Path]::GetTempPath()) 'someone-else') } 'does not match'
Test-Denied @{ ExpectedProfile = 'relative' } 'absolute'
Test-Denied @{ LocalData = (Join-Path ([IO.Path]::GetTempPath()) 'redirected') } 'Redirected'
Test-Denied @{ EnvironmentLocalData = (Join-Path ([IO.Path]::GetTempPath()) 'redirected') } 'Redirected'
Test-Denied @{ ExistingAppData = $true } 'Existing moddedMC'
Test-Denied @{ ExistingBackup = $true } 'Existing moddedMC'
Test-Denied @{ ExistingInstall = $true } 'Existing moddedMC'

$runner = Join-Path ([IO.Path]::GetTempPath()) 'runneradmin'
$runnerLocal = Join-Path (Join-Path $runner 'AppData') 'Local'
$opts = $baseline.Clone()
$opts.UserName = 'runneradmin'; $opts.GitHubActions = $true; $opts.RunnerEnvironment = 'github-hosted'
$opts.Profile = $runner; $opts.ExpectedProfile = $runner; $opts.LocalData = $runnerLocal; $opts.EnvironmentLocalData = $runnerLocal
Assert-FreshInstallProfile @opts

Assert-FreshInstallPorts -Ports @(25570, 25571, 25599, 25601)
foreach ($ports in @(@(25598, 25599, 25599, 25601), @(25599, 25600, 25599, 25601), @(0, 1, 25599, 25601), @(65535, 65536, 25599, 25601))) {
    $refused = $false
    try { Assert-FreshInstallPorts -Ports $ports } catch { $refused = $true }
    if (-not $refused) { throw "Unsafe test port set accepted" }
}
Write-Output 'Disposable profile and test port admission fixtures passed'

$serverGz = 'moddedmc-server-windows-x86_64.exe.gz'
$agentGz = 'moddedmc-agent-windows-x86_64.exe.gz'
$good = @('runtime.json', $serverGz, $agentGz)
Assert-FreshRuntimeDownloads -Completed $good -Attempted $good
foreach ($history in @(
    @{ Completed = @('runtime.json', $serverGz); Attempted = $good },
    @{ Completed = $good; Attempted = @('runtime.json', $serverGz) },
    @{ Completed = $good; Attempted = $good + 'moddedmc-server-windows-x86_64.exe' },
    @{ Completed = $good; Attempted = $good + 'moddedmc-agent-windows-x86_64.exe.111111111111.zst' },
    @{ Completed = $good + 'moddedmc-agent-windows-x86_64.exe'; Attempted = $good }
)) {
    $refused = $false
    try { Assert-FreshRuntimeDownloads @history } catch { $refused = $true }
    if (-not $refused) { throw 'Unsafe runtime request history accepted' }
}
Write-Output 'Exact gzip request-history fixtures passed'
