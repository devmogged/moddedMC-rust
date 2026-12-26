# Exercise staging and startup reporting without a Minecraft server or mod binaries.
$ErrorActionPreference = 'Stop'
$root = Split-Path $PSScriptRoot -Parent
$runRoot = [IO.Path]::GetFullPath((Join-Path $root 'run'))
$relative = "run/scenario-mod-staging-$([guid]::NewGuid().ToString('N'))"
$scratch = [IO.Path]::GetFullPath((Join-Path $root $relative))
if ([IO.Path]::GetDirectoryName($scratch) -ne $runRoot) { throw 'Test folder must be under run/' }

# Read the actual helper used by botstart, without executing the scenario script's main body.
function Test-BotReplacement {
    $tokens = $null
    $errors = $null
    $ast = [Management.Automation.Language.Parser]::ParseFile((Join-Path $PSScriptRoot 'scenario.ps1'), [ref]$tokens, [ref]$errors)
    if ($errors.Count -ne 0) { throw "Runner has parse errors: $errors" }
    $functions = @($ast.FindAll({
        param($node)
        $node -is [Management.Automation.Language.FunctionDefinitionAst] -and $node.Name -ceq 'Wait-PreviousBot'
    }, $true))
    if ($functions.Count -ne 1) { throw 'Expected one bot replacement guard' }
    . ([scriptblock]::Create($functions[0].Extent.Text))

    $shell = (Get-Process -Id $PID).Path
    $stub = @'
if ([Console]::ReadLine() -cne 'quit') { exit 42 }
MODE
'@
    foreach ($mode in 'active', 'delayed', 'timeout', 'failure', 'already-exited') {
        $body = switch ($mode) {
            'active' { 'exit 0' }
            'delayed' { 'Start-Sleep -Milliseconds 300; exit 0' }
            'timeout' { '[void][Console]::ReadLine(); exit 0' }
            'failure' { 'exit 7' }
            'already-exited' { 'exit 7' }
        }
        $encoded = [Convert]::ToBase64String([Text.Encoding]::Unicode.GetBytes($stub.Replace('MODE', $body)))
        $psi = [Diagnostics.ProcessStartInfo]::new($shell, "-NoProfile -EncodedCommand $encoded")
        $psi.UseShellExecute = $false
        $psi.RedirectStandardInput = $true
        $child = [Diagnostics.Process]::new()
        $child.StartInfo = $psi
        $launched = $false
        try {
            $launched = $child.Start()
            if (-not $launched) { throw 'Could not start the local process fixture' }
            if ($mode -ne 'active') {
                $child.StandardInput.WriteLine('quit')
                $child.StandardInput.Flush()
            }
            if ($mode -eq 'already-exited' -and -not $child.WaitForExit(10000)) {
                throw 'Mock prior process did not finish'
            }
            $requestedQuit = $mode -notin 'active', 'already-exited'
            $expected = switch ($mode) {
                'active' { 'already running' }
                'timeout' { 'did not exit after quit' }
                'failure' { 'exited with code 7 after quit' }
                default { $null }
            }
            $limit = if ($mode -eq 'timeout') { 100 } else { 10000 }
            $failure = $null
            try { Wait-PreviousBot $child $requestedQuit 'fixture' $limit }
            catch { $failure = $_.Exception.Message }
            if ($expected -and ($failure -notmatch [regex]::Escape($expected))) {
                throw "Expected $mode to reject with $expected, got $failure"
            }
            if (-not $expected -and ($failure -or -not $child.HasExited)) {
                throw "Expected $mode to permit replacement only after exit: $failure"
            }
            if ($mode -in 'active', 'timeout' -and $child.HasExited) {
                throw "Guard unexpectedly stopped the $mode process"
            }
        } finally {
            if ($launched -and -not $child.HasExited) { $child.Kill() }
            if ($launched) { $child.WaitForExit() }
            $child.Dispose()
        }
    }
    Write-Host 'scenario bot replacement guard test passed'
}

Test-BotReplacement

try {
    $explicit = Join-Path $scratch 'explicit'
    $defaults = Join-Path $scratch 'defaults'
    New-Item -ItemType Directory -Path $explicit, $defaults -Force | Out-Null
    [IO.File]::WriteAllText((Join-Path $explicit 'sample.mmc'), 'explicit archive')
    [IO.File]::WriteAllText((Join-Path $defaults 'sample.mmc'), 'scenario archive')
    [IO.File]::WriteAllText((Join-Path $defaults 'extra.mmc'), 'extra archive')
    $scenario = Join-Path $scratch 'scenario.txt'
    @("mods $relative/defaults/*.mmc", 'start', 'probe items execute if entity @e[type=minecraft:item]',
      'probe orbs execute if entity @e[type=minecraft:experience_orb]', 'stop') | Set-Content -LiteralPath $scenario

    $shell = (Get-Process -Id $PID).Path
    $stub = @'
[Console]::WriteLine('Started server; took 0s')
if ([Console]::ReadLine() -ne 'execute if entity @e[type=minecraft:item]') { exit 1 }
[Console]::WriteLine('System chat: Test passed. Count: 8750')
if ([Console]::ReadLine() -ne 'execute if entity @e[type=minecraft:experience_orb]') { exit 1 }
[Console]::WriteLine('Test passed, count: 1000')
if ([Console]::ReadLine() -ne 'stop') { exit 1 }
'@
    $encoded = [Convert]::ToBase64String([Text.Encoding]::Unicode.GetBytes($stub))
    foreach ($mode in 'explicit', 'scenario') {
        $options = @{
            Scenario = $scenario
            RunDir = "$relative/$mode-run"
            Exe = $shell
            ExeArgs = "-NoProfile -EncodedCommand $encoded"
            Keep = $true
            NoCache = $true
        }
        if ($mode -eq 'explicit') { $options.ModsDirectory = $explicit }
        & (Join-Path $PSScriptRoot 'scenario.ps1') @options
        if ($LASTEXITCODE -ne 0) { throw "Scenario runner failed in $mode mode" }

        $output = Join-Path $root $options.RunDir
        $sampleSource = if ($mode -eq 'explicit') { $explicit } else { $defaults }
        $log = Get-Content -LiteralPath (Join-Path $output 'scenario.log')
        if ($log -notcontains '[probe] items=8750' -or $log -notcontains '[probe] orbs=1000') {
            throw 'Lost an entity count from a successful command'
        }
        foreach ($name in 'sample.mmc', 'extra.mmc') {
            $source = if ($name -eq 'sample.mmc') { $sampleSource } else { $defaults }
            $expected = (Get-FileHash -LiteralPath (Join-Path $source $name)).Hash
            $actual = (Get-FileHash -LiteralPath (Join-Path $output "mods/$name")).Hash
            if ($actual -cne $expected) { throw "$mode/$name staged SHA256 $actual, expected $expected" }
            if ($log -cnotcontains "[mods] SHA256 $actual $name") {
                throw "$mode/$name staged SHA256 $actual is missing from scenario.log"
            }
            Write-Host "$mode/$name staged and reported SHA256 $actual"
        }
    }
    $driver = Join-Path $PSScriptRoot 'survival-playthrough.ps1'
    $artifacts = @{ Harness = $shell; ServerJar = $shell; Subject = $shell; Bot = $shell }
    try {
        & $driver @artifacts -Stage enchanting
        throw 'Headless enchanting silently passed'
    } catch {
        if ($_.Exception.Message -notmatch 'enchanting requires -Client') { throw }
    }

    # Exercise an actual restart-stage dispatch outside the old allowlist.
    # Intercept the child command here; the real scenario runner is tested below.
    $dispatch = @{ folder = $null; count = 0 }
    function powershell.exe {
        $path = $args[[array]::IndexOf($args, '-Scenario') + 1]
        $dispatch.folder = Split-Path $path -Parent
        $dispatch.count = $args[[array]::IndexOf($args, '-RequiredMmcCount') + 1]
        $global:LASTEXITCODE = 0
    }
    try {
        & $driver @artifacts -Stage villager-trade -Mods $defaults
        if ($dispatch.count -ne 2) { throw 'Restart stage omitted its two-package guard' }
    } finally {
        if ($dispatch.folder -and (Split-Path $dispatch.folder -Parent) -eq (Join-Path $root 'run/survival-playthrough') -and
            (Split-Path $dispatch.folder -Leaf) -match '^\d{8}-\d{6}-[a-f0-9]{8}$') {
            Remove-Item -LiteralPath $dispatch.folder -Recurse -Force
        }
    }

    # A good first boot cannot cover a missing or substituted package on
    # restart. Checking the package list must leave the fixture's cursor intact.
    @('start', 'expect moddedmc: loaded sample ', 'stop') * 2 | Set-Content -LiteralPath $scenario
    $stub = @'
$second = Test-Path -LiteralPath 'booted'
'yes' | Set-Content -LiteralPath 'booted'
$mode = if ($second) { 'MODE' } else { 'pass' }
[Console]::WriteLine('moddedmc: loaded sample 1.0 from mods/sample.mmc')
if ($mode -ne 'missing') {
    $file = if ($mode -eq 'wrong') { 'other.mmc' } else { 'extra.mmc' }
    [Console]::WriteLine("moddedmc: loaded extra 1.0 from mods/$file")
}
$count = if ($mode -eq 'total') { 1 } else { 2 }
[Console]::WriteLine("moddedmc: loaded $count mods in 1ms")
[Console]::WriteLine('Started server; took 0s')
if ([Console]::ReadLine() -ne 'stop') { exit 1 }
if ($mode -eq 'inactive') { [Console]::WriteLine('moddedmc: extra failed to register (code 1); its content is disabled') }
'@
    $failures = @{
        missing = 'Missing packages: extra\.mmc'
        wrong = 'Unexpected or repeated package: other\.mmc'
        total = 'Expected 2 loaded mods this boot'
        inactive = 'moddedmc: extra failed to register'
    }
    foreach ($mode in 'pass', 'missing', 'wrong', 'total', 'inactive') {
        $encoded = [Convert]::ToBase64String([Text.Encoding]::Unicode.GetBytes($stub.Replace('MODE', $mode)))
        $options = @{
            Scenario = $scenario; RunDir = "$relative/boot-$mode"; Exe = $shell
            ExeArgs = "-NoProfile -EncodedCommand $encoded"; ModsDirectory = $defaults
            RequiredMmcCount = 2; NoCache = $true
        }
        $report = @(& (Join-Path $PSScriptRoot 'scenario.ps1') @options 6>&1)
        if ($mode -eq 'pass' -and $LASTEXITCODE -eq 0 -and @($report -match 'ok: .*loaded sample ').Count -eq 2) { continue }
        if ($mode -ne 'pass' -and $LASTEXITCODE -eq 1 -and ($report -match "FAIL: $($failures[$mode])")) { continue }
        throw "Unexpected registration result for ${mode}: $report"
    }
    Write-Host 'scenario mod staging test passed'
} finally {
    if (Test-Path -LiteralPath $scratch) { Remove-Item -LiteralPath $scratch -Recurse -Force }
}
