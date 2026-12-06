# Survival progression checks

Run from the repository root in PowerShell with Java 25 or later on PATH and an official Java 26.3 server bundler. Build the native mods listed in [the BUJA manifest](../packs/buja/pack.toml) into one directory. The shared `.wt/server.ps1` provides the server and bot binaries. Use a debug `pack-dev` build with the engine changes under test when validating an engine branch.

```powershell
$binaries = 'N:\mmc-target\sol-survival\debug'
./scripts/survival-playthrough.ps1 -Harness "$binaries/moddedmc-harness.exe" -Subject "$binaries/pack-dev.exe" -Bot "$binaries/moddedmc-bot.exe" -ServerJar 'D:/minecraft/26.3/server.jar' -Mods 'cache/buja/mods' -Client
```

`-Mods` stages `.mmc` files on the subject and `pack-smoke` verifies their registration on both boots. Omit `-Mods` for a vanilla-mechanics baseline. Use `-Stage nether-eyes,dragon-victory,end-gateway,end-city` to select stages. `-Client` runs companion checks for the selected crafting, enchanting and End entry stages. Use `-RestartPort` and `-ClientPort` to reserve distinct game ports and their adjacent resource-pack ports for concurrent runs. `-KeepWorlds` preserves the headless world directories for investigation. Reports, fixture logs and input SHA-256 hashes are written under `run/survival-playthrough/`.

The headless scenarios cover mining, crafting, sleeping, food and smelting, zombie melee, cow behavior around wheat, natural light and biome spawn checks, villager professions, trading and breeding, the first raid wave after reloading Raid Omen, basic redstone, respawning, smithing, the grindstone, the anvil, and brewing. With Corpse staged, the respawn stage exercises corpse recovery and retained history. The vanilla baseline checks ordinary inventory drops.

Nether fixtures check portal travel, Piglin bartering, rod and pearl loot, and Eye of Ender crafting. The bot retains a rod from a generated fortress spawner and a smithing template from a generated bastion treasure chest across restarts. Another fixture throws an Eye, inserts Eyes into the twelve naturally generated stronghold frames, enters the End and checks that the portal and player dimension persist. The End fixtures also compare dragon part damage against Java and check arena movement at simulation distance 3, restart during dragon death, XP, the exit portal, the egg, gateway travel, and Elytra pickup from a generated End ship with Shulkers. The client hits one crystal, restarts the server and reconnects to the same dragon with the crystal still gone.

The fixtures use separate worlds and console setup for items, travel and terrain outside the behavior under test. A continuous run through naturally explored structures and spawn distributions needs its own playthrough.
