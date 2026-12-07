param([string] $Package = 'target/mods/lootr.mmc')
$ErrorActionPreference = 'Stop'
$root = Split-Path $PSScriptRoot -Parent
if (![IO.Path]::IsPathRooted($Package)) { $Package = Join-Path $root $Package }
$Package = (Resolve-Path -LiteralPath $Package).Path
$env:PATH = "$env:USERPROFILE/.cargo/bin;$env:PATH"
$env:MODDEDMC_PACK_BIND = '127.0.0.1:0'
Push-Location (Join-Path $root 'engine')
try {
    foreach ($allowed in @('false', 'true')) {
        $run = Join-Path $root "target/lootr-simulated-break-$allowed-$([Guid]::NewGuid().ToString('N'))"
        New-Item -ItemType Directory -Force "$run/mods","$run/config/lootr" | Out-Null
        Copy-Item -LiteralPath $Package -Destination "$run/mods/lootr.mmc"
        @('break_mode=never', "enable_fake_player_break=$allowed") |
            Set-Content -LiteralPath "$run/config/lootr/lifecycle.txt" -Encoding Ascii
        $env:MODDEDMC_TEST_LOOTR_RUN = $run
        $env:MODDEDMC_TEST_LOOTR_FAKE_BREAK = $allowed
        cargo test -p moddedmc-host --test lootr_simulated_break -- --ignored --exact simulated_player_break_policy
        if ($LASTEXITCODE) { throw "Lootr simulated-player policy failed ($allowed); artifacts: $run" }
    }
} finally {
    Pop-Location
    Remove-Item Env:MODDEDMC_TEST_LOOTR_RUN,Env:MODDEDMC_TEST_LOOTR_FAKE_BREAK,Env:MODDEDMC_PACK_BIND -ErrorAction SilentlyContinue
}
