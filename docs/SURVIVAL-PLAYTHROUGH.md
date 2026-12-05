# Survival progression checks

Run from the repository root in PowerShell with Java 25 on PATH and an official Java 26.3 server bundler. Supply the server, headless bot and differential harness built for the run.

```powershell
$binaries = 'N:\mmc-target\sol-survival\debug'
./scripts/survival-playthrough.ps1 -Harness "$binaries/moddedmc-harness.exe" -Subject "$binaries/pack-dev.exe" -Bot "$binaries/moddedmc-bot.exe" -ServerJar 'D:/minecraft/26.3/server.jar' -Client
```

Pass `-Mods <directory>` to stage the prepared pack's `.mmc` files on the subject. Omit it to establish a vanilla-mechanics baseline. The reports record SHA-256 fingerprints of the inputs. Use `-Stage end-arena` to rerun the End regression by itself. `-Client` also runs the companion checks for the selected stages, including the crafting menu and the End entry. `-KeepWorlds` preserves the headless world directories for investigation.

The [BUJA manifest](../packs/buja/pack.toml) defines the public native mods.
Stage the packages under `cache/buja-staged/mods` and install the approved
Saint's Dragons package made with `scripts/pack-saints-dragons.ps1`. The shared
server helper provides executables. The scenario stages the mods before the
server starts.

```powershell
$server = & 'N:\git repos\moddedMC-rust\.wt\server.ps1'
$paths = Get-ChildItem cache/buja-staged/mods -Filter '*.mmc' -File |
    Sort-Object Name | ForEach-Object { "cache/buja-staged/mods/$($_.Name)" }
$scenario = 'cache/buja-smoke.txt'
@('mods ' + ($paths -join ' ')) + (Get-Content tests/scenarios/survival-pack-smoke.txt) |
    Set-Content $scenario
./scripts/scenario.ps1 -Scenario $scenario -RunDir run/buja-smoke -Fresh -Port 27466 -Seed 12345 `
    -Exe "$server/pack-dev.exe" -BotExe "$server/moddedmc-bot.exe"
```

Check the server's registration log against the staged packages. Run the
differential suite with the same `-Mods cache/buja-staged/mods` directory.

The headless scenarios exercise mining and tool timing, crafting, the first night's bed, food and smelting, zombie melee combat, taking a villager profession, a repeater chain, inventory drops and respawning, and Nether portal activation and travel. They also check the fortress, bastion and End city locate results at fixed coordinates, brewing an Awkward Potion, throwing an Eye of Ender, and End portal activation and dragon startup. The End fixture puts a Survival bot through the portal at simulation distance 3 and checks that the naturally spawned dragon moves even though the central island is outside the player's simulation area. It also checks that the arena unloads after the bot leaves the End.

Each fixture starts a fresh world and uses console setup for items and terrain outside the mechanic under test. These fixtures leave natural exploration, spawn distributions, villager trading and breeding, raids, enchanting and repair menus, other brewing chains, and progression past dragon startup to further playthrough coverage.

The End restart fixture uses the subject-only scenario runner, which can stop and relaunch the same world. It verifies that the original dragon remains the only dragon, that the player rejoins in the End, and that a destroyed crystal stays gone.

```powershell
./scripts/scenario.ps1 -Scenario tests/scenarios/survival-end-restart.txt -RunDir run/survival-end-restart -Fresh -Port 27462 -Seed 12345 -Exe "$binaries/pack-dev.exe" -BotExe "$binaries/moddedmc-bot.exe"
```
