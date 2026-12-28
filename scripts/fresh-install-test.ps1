# Fresh-install smoke only. Run in a fresh disposable Windows Sandbox with networking
# disabled (or a disposable, offline GitHub-hosted Windows runner), never a normal user profile.
# Admission checks are indicators, not proof: provision the fresh VM from a trusted host first.
# The supplied installer, runtime executables and optional mod are trusted code inside that VM.
# Requires a trusted Python 3 installation in the disposable VM for the fixture validator.
# Installs the named candidate setup into scratch, serves its verified runtime on loopback,
# checks the gzip downloads, agent and server-list response, then uninstalls.
# This script never deletes the profile's app data; destroy the disposable environment after use.
# Not an actual Minecraft gameplay join, update/restore rehearsal, or promotion receipt.
#   scripts\fresh-install-test.ps1 -CandidateDirectory <release files> -ReleaseTag <vX.Y.Z>
#       -DisposableProfileRoot <current sandbox user profile> [-Mod <x.mmc>]
# The candidate folder must include the tagged installer, runtime.json, and every declared raw/gzip/delta file.
param(
    [Parameter(Mandatory)] [string] $CandidateDirectory,
    [Parameter(Mandatory)] [string] $ReleaseTag,
    [Parameter(Mandatory)] [string] $DisposableProfileRoot,
    [string] $Mod,
    [string] $Python = 'python',
    [int] $Port = 25570
)
$ErrorActionPreference = 'Stop'
. (Join-Path $PSScriptRoot 'fresh-install-safety.ps1')
$results = [Collections.Generic.List[object]]::new()
function Check($name, [scriptblock] $test, [switch] $NonBlocking) {
    try { $detail = & $test; $results.Add([pscustomobject]@{ Check = $name; Result = 'PASS'; Detail = "$detail" }) }
    catch {
        $results.Add([pscustomobject]@{ Check = $name; Result = 'FAIL'; Detail = $_.Exception.Message })
        if (-not $NonBlocking) { throw }
    }
}
function Wait-Until([scriptblock] $condition, [int] $seconds, [string] $what) {
    $deadline = (Get-Date).AddSeconds($seconds)
    while ((Get-Date) -lt $deadline) { if (& $condition) { return }; Start-Sleep -Milliseconds 500 }
    throw "timed out waiting for $what"
}

# No registry/data inspection or writes before actual identity and known-folder admission.
$profile = [Environment]::GetFolderPath([Environment+SpecialFolder]::UserProfile)
$localData = [Environment]::GetFolderPath([Environment+SpecialFolder]::LocalApplicationData)
$admission = @{
    Windows = [Environment]::OSVersion.Platform -eq [PlatformID]::Win32NT
    VirtualMachine = $true # identity-only precheck; validated below before any registry or file writes
    UserName = [Environment]::UserName
    GitHubActions = $env:GITHUB_ACTIONS -ceq 'true'
    RunnerEnvironment = $env:RUNNER_ENVIRONMENT
    Profile = $profile; ExpectedProfile = $DisposableProfileRoot
    LocalData = $localData; EnvironmentLocalData = $env:LOCALAPPDATA
    HasDefaultRoute = $false; HasActiveAdapter = $false; ExistingAppData = $false; ExistingBackup = $false; ExistingInstall = $false
}
Assert-FreshInstallProfile @admission
$admission.VirtualMachine = (Get-CimInstance Win32_ComputerSystem).Model -match 'Virtual Machine'
# The app may automatically check for app updates. Do not allow a public installer to
# silently supersede the exact candidate in a fresh-install fixture.
$admission.HasDefaultRoute = @(Get-NetRoute | Where-Object DestinationPrefix -in @('0.0.0.0/0', '::/0')).Count -gt 0
$admission.HasActiveAdapter = @(Get-NetAdapter | Where-Object Status -eq 'Up').Count -gt 0
Assert-FreshInstallProfile @admission
foreach ($folder in @($profile, (Split-Path $localData -Parent), $localData)) {
    $item = Get-Item -LiteralPath $folder -Force
    if ($item.Attributes -band [IO.FileAttributes]::ReparsePoint) { throw 'Profile data paths may not be reparse points.' }
}
$appData = Join-Path $localData 'gg.devmogged.moddedmc'
# Inspect directory entries rather than following even a dangling data-directory link.
$entries = @(Get-ChildItem -LiteralPath $localData -Force)
$admission.ExistingAppData = @($entries | Where-Object Name -ieq 'gg.devmogged.moddedmc').Count -gt 0
$admission.ExistingBackup = @($entries | Where-Object Name -ieq 'gg.devmogged.moddedmc.before-fresh-test').Count -gt 0
foreach ($key in @('HKCU:\Software\Microsoft\Windows\CurrentVersion\Uninstall',
                   'HKLM:\Software\Microsoft\Windows\CurrentVersion\Uninstall',
                   'HKLM:\Software\WOW6432Node\Microsoft\Windows\CurrentVersion\Uninstall')) {
    if (Test-Path -LiteralPath $key) {
        foreach ($entry in (Get-ChildItem -LiteralPath $key)) {
            if ((Get-ItemProperty -LiteralPath $entry.PSPath).DisplayName -ieq 'moddedMC') {
                $admission.ExistingInstall = $true
            }
        }
    }
}
Assert-FreshInstallProfile @admission

if (Get-Process moddedmc-app, moddedMC, moddedmc-agent, moddedmc-server, pack-dev -ErrorAction SilentlyContinue) {
    throw 'Existing server, agent or app process found; use a new disposable environment.'
}
Assert-FreshInstallPorts -Ports @($Port, ($Port + 1), 25599, 25601)
foreach ($portToCheck in @($Port, ($Port + 1), 25599, 25601)) {
    $probe = [Net.Sockets.TcpListener]::new([Net.IPAddress]::Loopback, $portToCheck)
    try { $probe.Start() } catch { throw "Test port $portToCheck is already occupied." } finally { $probe.Stop() }
}
if ($ReleaseTag -cnotmatch '^v(?:0|[1-9]\d*)\.(?:0|[1-9]\d*)\.(?:0|[1-9]\d*)(?:-[0-9A-Za-z-]+(?:\.[0-9A-Za-z-]+)*)?$') {
    throw 'Expected the literal release tag vX.Y.Z or vX.Y.Z-pre.'
}
if (-not (Test-Path -LiteralPath $CandidateDirectory -PathType Container)) { throw 'Missing candidate directory.' }
$Installer = Join-Path $CandidateDirectory "moddedMC_$($ReleaseTag.Substring(1))_x64-setup.exe"
if (-not (Get-Command -Name $Python -CommandType Application -ErrorAction SilentlyContinue)) { throw 'Fixture validator requires trusted Python 3 in the disposable VM.' }
if ($Mod -and [IO.Path]::GetExtension($Mod) -ine '.mmc') { throw 'The optional drop-in package must be an .mmc file.' }
foreach ($inputFile in @($Installer) + @($Mod | Where-Object { $_ })) {
    if (-not (Test-Path -LiteralPath $inputFile -PathType Leaf)) { throw "Missing supplied candidate file: $inputFile" }
}
$root = Join-Path $localData "moddedmc-fresh-$([Guid]::NewGuid().ToString('N'))"
$api = 'http://127.0.0.1:25599'
$exe = "$appData\runtime\moddedmc-server.exe"
$agentExe = "$appData\runtime\moddedmc-agent.exe"
$listener = $null; $app = $null; $installAttempted = $false; $runtimeReceipt = $null; $requestLog = $null; $attemptLog = $null
$previousManifest = [Environment]::GetEnvironmentVariable('MODDEDMC_RUNTIME_MANIFEST', 'Process')
$previousHome = [Environment]::GetEnvironmentVariable('MODDEDMC_HOME', 'Process')

function Get-OwnedProcess([string] $Name, [string] $Path) {
    Get-Process -Name $Name -ErrorAction SilentlyContinue | Where-Object {
        try { $_.Path -ieq $Path } catch { $false }
    }
}
function Test-OwnedPort([string] $Name, [string] $Path, [int] $LocalPort) {
    $processes = @(Get-OwnedProcess $Name $Path)
    if ($processes.Count -ne 1) { return $false }
    $listeners = @(Get-NetTCPConnection | Where-Object { $_.State -eq 'Listen' -and $_.LocalPort -eq $LocalPort })
    return $listeners.Count -gt 0 -and @($listeners | Where-Object OwningProcess -ne $processes[0].Id).Count -eq 0
}
function Test-AgentOwnsPort { Test-OwnedPort 'moddedmc-agent' $agentExe 25599 }
function Invoke-FreshApi {
    param([Parameter(Mandatory)] [string] $Path, [string] $Method = 'Get', [string] $ContentType,
          [string] $Body, [string] $InFile, [int] $TimeoutSec = 10)
    if (-not (Test-AgentOwnsPort)) { throw 'The expected test agent does not own the local API port.' }
    $arguments = @{ Uri = "$api$Path"; Method = $Method; TimeoutSec = $TimeoutSec }
    if ($ContentType) { $arguments.ContentType = $ContentType }
    if ($PSBoundParameters.ContainsKey('Body')) { $arguments.Body = $Body }
    if ($InFile) { $arguments.InFile = $InFile }
    Invoke-RestMethod @arguments
}

# Create a new directory, never reuse or rename an existing app data directory.
New-Item -ItemType Directory -Path $root | Out-Null
try {
    New-Item -ItemType Directory "$root\release", "$root\home" | Out-Null
    # A local copy of the release, laid out like the GitHub one.
    $installerCopy = "$root\candidate-setup.exe"
    $copies = @(@{ Source = $Installer; Destination = $installerCopy })
    $modCopy = $null
    if ($Mod) {
        New-Item -ItemType Directory "$root\mod-input" | Out-Null
        $modCopy = Join-Path "$root\mod-input" (Split-Path $Mod -Leaf)
        $copies += @{ Source = $Mod; Destination = $modCopy }
    }
    Check 'Stage exact supplied installer and optional mod' {
        foreach ($copy in $copies) {
            $expected = (Get-FileHash -LiteralPath $copy.Source -Algorithm SHA256).Hash
            Copy-Item -LiteralPath $copy.Source -Destination $copy.Destination
            if ((Get-FileHash -LiteralPath $copy.Destination -Algorithm SHA256).Hash -ne $expected) {
                throw "Staged candidate differs from supplied $($copy.Source)"
            }
        }
        "verified installer SHA-256 $((Get-FileHash -LiteralPath $installerCopy -Algorithm SHA256).Hash.ToLower())"
    }
    $base = 'http://127.0.0.1:25601/'
    $runtimeReceipt = Join-Path $root 'runtime-fixture-receipt.json'
    $requestLog = Join-Path $root 'runtime-requests.txt'
    $attemptLog = Join-Path $root 'runtime-attempts.txt'
    Check 'Stage exact candidate runtime payload' {
        & $Python -E -s -B (Join-Path $PSScriptRoot 'rehearsal_candidate.py') --source $CandidateDirectory --destination "$root\release" --tag $ReleaseTag --port 25601 --receipt $runtimeReceipt
        if ($LASTEXITCODE -ne 0) { throw 'The supplied runtime candidate did not verify' }
        $evidence = Get-Content -LiteralPath $runtimeReceipt -Raw | ConvertFrom-Json
        if ($evidence.tag -cne $ReleaseTag) { throw 'Staged runtime receipt does not match requested tag' }
        "exact $ReleaseTag runtime manifest and verified local asset copies"
    }
    $listener = Start-Job -ArgumentList "$root\release", $base, $runtimeReceipt, $requestLog, $attemptLog {
        param($dir, $prefix, $receipt, $log, $attempts)
        $allowed = @("runtime.json") + @((Get-Content -LiteralPath $receipt -Raw | ConvertFrom-Json).assets | ForEach-Object file)
        $http = [Net.HttpListener]::new(); $http.Prefixes.Add($prefix); $http.Start()
        while ($true) {
            $context = $http.GetContext()
            $name = $context.Request.Url.AbsolutePath.TrimStart('/')
            if ($name -cin $allowed -and $context.Request.HttpMethod -ceq 'GET') {
                [IO.File]::AppendAllText($attempts, "$name`n")
                $file = Join-Path $dir $name
                $stream = [IO.File]::OpenRead($file)
                try {
                    $context.Response.ContentLength64 = $stream.Length
                    $stream.CopyTo($context.Response.OutputStream)
                    [IO.File]::AppendAllText($log, "$name`n")
                } finally { $stream.Dispose() }
            } else { $context.Response.StatusCode = 404 }
            $context.Response.Close()
        }
    }

    Check 'Local runtime fixture is ready' {
        Wait-Until {
            try { (Invoke-RestMethod ($base + 'runtime.json') -TimeoutSec 2).version -ceq $ReleaseTag }
            catch { $false }
        } 30 'isolated runtime manifest'
        'loopback runtime manifest available'
    }

    $env:MODDEDMC_RUNTIME_MANIFEST = ($base + 'runtime.json')
    $env:MODDEDMC_HOME = "$root\home"
    Check 'Installer runs silently' {
        $script:installAttempted = $true
        $p = Start-Process $installerCopy -WorkingDirectory $root -ArgumentList '/S', "/D=$root\app" -PassThru -Wait
        if ($p.ExitCode) { throw "exit code $($p.ExitCode)" }
        if (-not (Test-Path "$root\app\moddedMC.exe")) { throw 'moddedMC.exe not installed' }
        "installed to $root\app"
    }

    Check 'First launch installs the server files' {
        $script:app = Start-Process "$root\app\moddedMC.exe" -WorkingDirectory "$root\app" -PassThru
        Wait-Until { (Get-Content "$appData\runtime\version.txt" -ErrorAction SilentlyContinue) -ceq $ReleaseTag } 120 'version.txt'
        foreach ($role in 'server', 'agent') {
            $got = (Get-FileHash "$appData\runtime\moddedmc-$role.exe" -Algorithm SHA256).Hash
            $want = (Get-FileHash "$root\release\moddedmc-$role-windows-x86_64.exe" -Algorithm SHA256).Hash
            if ($got -ne $want) { throw "$role differs from the release" }
        }
        Wait-Until {
            $requests = @(Get-Content -LiteralPath $requestLog -ErrorAction SilentlyContinue)
            ($requests -ccontains 'moddedmc-server-windows-x86_64.exe.gz') -and
                ($requests -ccontains 'moddedmc-agent-windows-x86_64.exe.gz')
        } 5 'both exact gzip downloads'
        $requests = @(Get-Content -LiteralPath $requestLog)
        Assert-FreshRuntimeDownloads -Completed $requests -Attempted @(Get-Content -LiteralPath $attemptLog)
        'both candidate gzip files downloaded and installed executable SHA-256 verified'
    }

    Check 'The app starts the agent' {
        Wait-Until {
            if (-not (Test-AgentOwnsPort)) { return $false }
            try { Invoke-FreshApi '/v1/device' -TimeoutSec 2 | Out-Null; $true } catch { $false }
        } 60 'the test agent'
        $agentProc = @(Get-OwnedProcess 'moddedmc-agent' $agentExe)[0]
        if (-not (Test-Path "$root\home\agent.toml")) { throw 'agent did not use the fresh home' }
        "pid $($agentProc.Id)"
    }

    Check 'Make a server' {
        Invoke-FreshApi -Method Post "/v1/servers" -ContentType application/json `
            -Body (@{ name = 'fresh'; exe = $exe; port = $Port } | ConvertTo-Json) | Out-Null
        $created = @(Invoke-FreshApi "/v1/servers" | Where-Object name -eq fresh)
        if ($created.Count -ne 1) { throw 'Fresh server was not created exactly once' }
        $created[0].state
    }

    Check 'Change its settings' {
        $config = Invoke-FreshApi "/v1/servers/fresh/config"
        $config.motd = 'fresh install test'; $config.max_players = 7
        Invoke-FreshApi -Method Put "/v1/servers/fresh/config" -ContentType application/json -Body ($config | ConvertTo-Json -Depth 5) | Out-Null
        $after = Invoke-FreshApi "/v1/servers/fresh/config"
        if ($after.motd -ne 'fresh install test' -or $after.max_players -ne 7) { throw 'settings did not stick' }
        "motd and max players saved"
    }

    if ($modCopy) {
        Check 'Add a drop-in mod' {
            $name = Split-Path $modCopy -Leaf
            Invoke-FreshApi -Method Put "/v1/servers/fresh/mods/$name" -InFile $modCopy -ContentType application/octet-stream | Out-Null
            $staged = @(Invoke-FreshApi "/v1/servers/fresh/mods" | Where-Object file -ceq $name)
            if ($staged.Count -ne 1 -or $staged[0].bytes -ne (Get-Item -LiteralPath $modCopy).Length) { throw 'Drop-in mod was not staged exactly once' }
            $staged[0] | ConvertTo-Json -Compress -Depth 3
        }
    }

    Check 'Start it and check the server list response' {
        Invoke-FreshApi -Method Post "/v1/servers/fresh/start" | Out-Null
        Wait-Until { ((Invoke-FreshApi "/v1/servers") | Where-Object name -eq fresh).state -eq 'running' } 120 'running'
        $reply = $null
        Wait-Until {
            if (-not (Test-OwnedPort 'moddedmc-server' $exe $Port)) { return $false }
            $c = $null
            try {
                $c = [Net.Sockets.TcpClient]::new('127.0.0.1', $Port); $s = $c.GetStream(); $s.ReadTimeout = 5000
                $host_ = [Text.Encoding]::ASCII.GetBytes('127.0.0.1')
                $body = [byte[]](0x00, 0xFF, 0x05, $host_.Length) + $host_ + [byte[]](($Port -shr 8), ($Port -band 0xFF), 0x01)
                $s.Write([byte[]]($body.Length) + $body, 0, $body.Length + 1); $s.Write([byte[]](0x01, 0x00), 0, 2)
                $buf = New-Object byte[] 4096; $n = 0
                do { $k = $s.Read($buf, $n, $buf.Length - $n); $n += $k } while ($k -gt 0 -and $n -lt 200)
                $script:reply = [Text.Encoding]::UTF8.GetString($buf, 0, $n); $true
            } catch { $false } finally { if ($c) { $c.Dispose() } }
        } 60 'a ping reply'
        if ($script:reply -notmatch 'fresh install test') { throw "ping reply lacks the motd: $($script:reply)" }
        'answers with the new motd'
    }

    Check 'C-runtime marker smoke' {
        # Fast string smoke only; not a complete PE dependency analysis.
        $missing = foreach ($p in $exe, "$appData\runtime\moddedmc-agent.exe", "$root\app\moddedMC.exe") {
            $bytes = [IO.File]::ReadAllBytes($p); $text = [Text.Encoding]::ASCII.GetString($bytes)
            if ($text -match 'VCRUNTIME140\.dll') { Split-Path $p -Leaf }
        }
        if ($missing) { throw "needs VCRUNTIME140.dll: $($missing -join ', ')" }
        'no literal VCRUNTIME140.dll marker found'
    }

    Check 'Quit stops the test processes' {
        Invoke-FreshApi -Method Post "/v1/shutdown" | Out-Null
        Wait-Until { -not (Get-OwnedProcess 'moddedmc-agent' $agentExe) -and -not (Get-OwnedProcess 'moddedmc-server' $exe) } 60 'the test agent and server to exit'
        'agent and server exited'
    }
} catch {
    if ($results.Result -notcontains 'FAIL') {
        $results.Add([pscustomobject]@{ Check = 'Rehearsal setup'; Result = 'FAIL'; Detail = $_.Exception.Message })
    }
    Write-Warning 'Stopped at the first failure; remaining smoke checks did not run.'
} finally {
    if ($app -and -not $app.HasExited) { Stop-Process -InputObject $app -Force -ErrorAction SilentlyContinue }
    foreach ($process in @(Get-OwnedProcess 'moddedmc-agent' $agentExe) + @(Get-OwnedProcess 'moddedmc-server' $exe)) {
        Stop-Process -InputObject $process -Force -ErrorAction SilentlyContinue
    }
    [Environment]::SetEnvironmentVariable('MODDEDMC_RUNTIME_MANIFEST', $previousManifest, 'Process')
    [Environment]::SetEnvironmentVariable('MODDEDMC_HOME', $previousHome, 'Process')
    if ($listener) { Stop-Job $listener; Remove-Job $listener -Force }
    if (@($results | Where-Object { $_.Check -eq 'First launch installs the server files' -and $_.Result -eq 'PASS' }).Count) {
        Check 'No raw or delta fallback anywhere in the smoke' {
            Assert-FreshRuntimeDownloads -Completed @(Get-Content -LiteralPath $requestLog) -Attempted @(Get-Content -LiteralPath $attemptLog)
            'both gzip transfers completed; no fallback attempted'
        } -NonBlocking
    }
    if ($installAttempted) {
        Check 'Uninstaller runs silently' {
            $uninstaller = "$root\app\uninstall.exe"
            if (-not (Test-Path -LiteralPath $uninstaller -PathType Leaf)) { throw 'uninstall.exe not installed' }
            $p = Start-Process $uninstaller -WorkingDirectory "$root\app" -ArgumentList '/S' -PassThru -Wait
            if ($p.ExitCode -ne 0) { throw "exit code $($p.ExitCode)" }
            Wait-Until { -not (Test-Path "$root\app\moddedMC.exe") } 30 'files to go'
            "exit code $($p.ExitCode)"
        } -NonBlocking
    }
    # Preserve the local candidate and GET receipts in the smoke log before scratch cleanup.
    if ($runtimeReceipt -and (Test-Path -LiteralPath $runtimeReceipt -PathType Leaf)) {
        Write-Output ('Runtime fixture receipt: ' + (Get-Content -LiteralPath $runtimeReceipt -Raw))
    }
    if ($attemptLog -and (Test-Path -LiteralPath $attemptLog -PathType Leaf)) {
        Write-Output ('Attempted loopback GETs: ' + ((Get-Content -LiteralPath $attemptLog) -join ', '))
    }
    if ($requestLog -and (Test-Path -LiteralPath $requestLog -PathType Leaf)) {
        Write-Output ('Completed loopback GETs: ' + ((Get-Content -LiteralPath $requestLog) -join ', '))
    }
    # The GUID scratch directory is ours. Never remove or rename the Windows app data folder.
    Remove-Item -LiteralPath $root -Recurse -Force -ErrorAction SilentlyContinue
}
$results | Format-Table -AutoSize -Wrap
if ($results.Result -contains 'FAIL') { exit 1 }
