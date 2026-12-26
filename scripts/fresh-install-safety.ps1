# Pure admission checks for the disposable Windows fresh-install smoke test.
function Assert-FreshInstallProfile {
    param(
        [bool] $Windows,
        [bool] $VirtualMachine,
        [string] $UserName,
        [bool] $GitHubActions,
        [string] $RunnerEnvironment,
        [string] $Profile,
        [string] $ExpectedProfile,
        [string] $LocalData,
        [string] $EnvironmentLocalData,
        [bool] $HasDefaultRoute,
        [bool] $HasActiveAdapter,
        [bool] $ExistingAppData,
        [bool] $ExistingBackup,
        [bool] $ExistingInstall
    )
    if (-not $Windows) { throw 'Fresh-install testing needs a disposable Windows environment.' }
    $sandbox = $UserName -ieq 'WDAGUtilityAccount'
    $hosted = $GitHubActions -and $RunnerEnvironment -ceq 'github-hosted' -and $UserName -ieq 'runneradmin'
    if (-not $VirtualMachine -or -not ($sandbox -or $hosted)) {
        throw 'Only a disposable Windows Sandbox or GitHub-hosted Windows runner may run this installer smoke test.'
    }
    if ($HasDefaultRoute -or $HasActiveAdapter) { throw 'Disconnect the disposable environment from external networks before testing.' }
    foreach ($path in @($Profile, $ExpectedProfile, $LocalData, $EnvironmentLocalData)) {
        if (-not $path -or -not [IO.Path]::IsPathRooted($path)) { throw 'Expected absolute disposable profile paths.' }
    }
    $actual = [IO.Path]::GetFullPath($Profile).TrimEnd([char[]]@([IO.Path]::DirectorySeparatorChar, [IO.Path]::AltDirectorySeparatorChar))
    $expected = [IO.Path]::GetFullPath($ExpectedProfile).TrimEnd([char[]]@([IO.Path]::DirectorySeparatorChar, [IO.Path]::AltDirectorySeparatorChar))
    if ($actual -ine $expected -or (Split-Path $actual -Leaf) -ine $UserName) {
        throw 'Current Windows profile does not match the named disposable profile.'
    }
    $expectedData = Join-Path (Join-Path $actual 'AppData') 'Local'
    if ([IO.Path]::GetFullPath($LocalData) -ine $expectedData -or
        [IO.Path]::GetFullPath($EnvironmentLocalData) -ine $expectedData) {
        throw 'Redirected or mismatched local app data is not safe for this test.'
    }
    if ($ExistingAppData -or $ExistingBackup -or $ExistingInstall) {
        throw 'Existing moddedMC data, backup or installation found; use a new disposable environment instead.'
    }
}

function Assert-FreshInstallPorts {
    param([int[]] $Ports)
    if (@($Ports | Select-Object -Unique).Count -ne $Ports.Count -or
        @($Ports | Where-Object { $_ -lt 1024 -or $_ -gt 65535 }).Count) {
        throw 'Fresh-install test ports must be distinct and within 1024-65535.'
    }
}

function Assert-FreshRuntimeDownloads {
    param([string[]] $Completed, [string[]] $Attempted)
    $observed = @($Completed) + @($Attempted)
    foreach ($role in @('server', 'agent')) {
        $name = "moddedmc-$role-windows-x86_64.exe"
        if ($Completed -cnotcontains "$name.gz" -or $Attempted -cnotcontains "$name.gz") {
            throw "Missing candidate gzip download: $name.gz"
        }
        if ($observed -ccontains $name) { throw "Unexpected uncompressed fallback: $name" }
    }
    if (@($observed | Where-Object { $_ -clike '*.zst' }).Count) {
        throw 'Fresh install unexpectedly requested a delta.'
    }
}
