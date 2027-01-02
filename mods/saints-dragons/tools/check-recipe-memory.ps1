# Compare saved per-player recipe state in an empty test world. No launcher,
# original mod data, external service, or personal Minecraft profile is used.
[CmdletBinding()]
param([ValidateRange(1, 65535)] [int]$Port = 25752)
$ErrorActionPreference = 'Stop'
$root = [IO.Path]::GetFullPath((Join-Path $PSScriptRoot '../../..'))
$relative = 'run/saints-recipe-memory-' + [Guid]::NewGuid().ToString('N')
$dir = Join-Path $root $relative
New-Item -ItemType Directory -Path $dir -ErrorAction Stop | Out-Null
# The scenario harness preserves an existing pumpkin.toml. The fresh GUID
# directory is intentional: -Fresh would erase this exact configuration.
[IO.File]::WriteAllText((Join-Path $dir 'pumpkin.toml'), @"
allow_flight = true
[telemetry]
enabled = false
[recipe]
send_recipes = false
[networking.java]
address = "127.0.0.1:$Port"
online_mode = false
encryption = false
view_distance = 4
simulation_distance = 4
[networking.java.compression]
enabled = false
[networking.bedrock]
enabled = false
online_mode = false
[networking.bedrock.authentication]
enabled = false
[plugins]
allowed_permissions = ["fs.read.data", "fs.write.data"]
"@)
& (Join-Path $root 'scripts/scenario.ps1') -Scenario 'tests/fixtures/saints-dragons-recipe-memory/two-players.txt' -RunDir $relative -Port $Port -RequiredMmcCount 1 -NoCache -FailFast
if ($LASTEXITCODE -ne 0) { throw "Recipe-memory scenario failed; inspect $relative." }
