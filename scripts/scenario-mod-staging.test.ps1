# Exercise staging and startup reporting without a Minecraft server or mod binaries.
$ErrorActionPreference = 'Stop'
$root = Split-Path $PSScriptRoot -Parent
$runRoot = [IO.Path]::GetFullPath((Join-Path $root 'run'))
$relative = "run/scenario-mod-staging-$([guid]::NewGuid().ToString('N'))"
$scratch = [IO.Path]::GetFullPath((Join-Path $root $relative))
if ([IO.Path]::GetDirectoryName($scratch) -ne $runRoot) { throw 'Test folder must be under run/' }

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
    Write-Host 'scenario mod staging test passed'
} finally {
    if (Test-Path -LiteralPath $scratch) { Remove-Item -LiteralPath $scratch -Recurse -Force }
}
