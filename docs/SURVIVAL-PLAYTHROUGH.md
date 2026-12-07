# Survival progression checks

Run from the repository root in PowerShell with Java 25 or later on PATH and an official Java 26.3 server bundler. Use the [pack build instructions](PACKS.md#packtoml) to package the native ports in [the BUJA manifest](../packs/buja/pack.toml) into one directory. The shared `.wt/server.ps1` provides the server and bot binaries. Build `moddedmc-harness` with `--profile pack` through `.wt/build.ps1` using the [explicit argument array](ENGINEERING-EXECUTION.md#4-one-validation-gate-per-worktree). Use the same profile for a server build that includes local engine changes.

```powershell
$binaries = & 'N:\git repos\moddedMC-rust\.wt\server.ps1'
$harness = 'N:\mmc-target\sol-survival\pack\moddedmc-harness.exe'
$env:MMC_CLIENT_WAIT = 'block'
./scripts/survival-playthrough.ps1 -Harness $harness -Subject "$binaries/pack-dev.exe" -Bot "$binaries/moddedmc-bot.exe" -ServerJar 'D:/minecraft/26.3/server.jar' -Mods 'cache/buja/mods' -Client
```

`-Mods` stages `.mmc` files on the subject. `pack-smoke` and `journey` verify their registration on each boot. Omit `-Mods` for a vanilla-mechanics baseline. Use `-Stage journey` to run the connected scenario by itself. `-Client` runs companion checks for the selected crafting, enchanting, End entry and dragon victory stages. Use `-RestartPort` and `-ClientPort` to reserve distinct game ports and their adjacent resource-pack ports for concurrent runs. `-KeepWorlds` preserves the headless world directories for investigation. Reports, fixture logs and input SHA-256 hashes are written under `run/survival-playthrough/`.

Client worlds and screenshots use the short `run/cl` directory for Windows save paths. Each report records the location of its screenshots. Use `-ClientRunRoot` to select a shorter absolute directory if your checkout is deeply nested.

With `-Mods`, the subject uses Java packet compression for large recipe books. Use a bot built from the same checkout. The differential and client harnesses allow up to ten minutes for the subject server to assemble the resource pack and boot.

The fresh-spawn scenario mines an oak log placed within the generated spawn area and checks that the bot still has it after restart. The headless suite covers spawn protection on fresh and administered servers, mining, crafting, sleeping, food and smelting, zombie melee, cow behavior around wheat, natural light and biome spawn checks, villager professions, trading and breeding, the first raid wave after reloading Raid Omen, basic redstone, respawning, smithing, the grindstone, the anvil, and brewing. With Corpse staged, the respawn stage exercises corpse recovery and retained history. The vanilla baseline checks ordinary inventory drops.

The `spawn-radius` differential checks the only dry landing column within radius one on both initial join and death respawn, including the near-world-border radius override. The `natural-crafting` stage requires the BUJA mod directory: its seed 12345 route follows the generated forest, harvests the oak, crafts a table and sticks in the player grid, places the table, and crafts a wooden pickaxe without supplied items or teleportation. The bot waits for the relevant received inventory state before dependent clicks. With `-Client`, its separate graphical scenario checks a controlled six-log shift-craft, table placement and pickaxe crafting, then checks the inventory and table after reconnect. The `nether-advancement` stage exercises the 6999/7000-block boundary, origin persistence and clearing, and the graphical advancement screen.

Acceptance on the engine revision `fc6d4d4fe` is recorded in [#2465](https://github.com/devmogged/moddedMC-rust/issues/2465). The 31-mod natural start and restart passed, the Java spawn differential had zero differences, and the Nether scenario passed all three boots. The real-client spawn and Nether scenarios passed 31 and 80 steps respectively. The 30-mod crafting run passed all 88 preceding checks including both pack reloads, crafting and reconnect, but its final strict render check failed on unrelated Lootr, Recruits and Siege Weapons models ([#2471](https://github.com/devmogged/moddedMC-rust/issues/2471)). A no-mod control passed all 90 steps, including the strict render check; it used the same crafting fixture with only the two `wait_resource_pack` commands changed to `required: false`. The committed modded fixture still requires a pack and retains the strict render assertion.

The native wall texture fix [#2494](https://github.com/devmogged/moddedMC-rust/pull/2494) and its source-built wall-package checks [#2479](https://github.com/devmogged/moddedMC-rust/issues/2479) are complete. With diagnostic item and wall art replacements, the original 30-mod crafting fixture passed 90/90, including strict render diagnostics. The separate [item icon regression](../tests/client/survival-pack-item-icons.txt), merged in [#2538](https://github.com/devmogged/moddedMC-rust/pull/2538), passed 149/149 with 28 verified package candidates and two diagnostic Lootr/Recruits archives. Both reloads had empty strict renderer error arrays, all 18 item icons were inspected before and after restart, and the logical item counts persisted. The exact diagnostic inputs, server hash and reports are recorded in #2471. These results establish the integration of the proposed presentation fixes; they do not accept the diagnostic archives as release packages.

For the final #2465/#2471 check, stage the same 30-package set with the corrected source-built Lootr and Recruits packages replacing the diagnostic archives. Record the source revisions and SHA-256 hashes for the packages and server, verify all 30 mods load on both boots, and run both unmodified real-client scenarios against the same inputs. For example, using the `$harness` and `$binaries` from above, with a verified package directory and reserved client port:

```powershell
$mods = 'cache/buja/mods'
& $harness client tests/client/survival-inventory-crafting.txt --subject "$binaries/pack-dev.exe" --subject-mods $mods --port 25651 --run-root run/cl --json
& $harness client tests/client/survival-pack-item-icons.txt --subject "$binaries/pack-dev.exe" --subject-mods $mods --port 25651 --run-root run/cl --json
```

Require both reports to pass, inspect the crafting and item screenshots, and check the strict renderer assertions without changing their scope. The final source-built combined-pack acceptance remains open until this evidence is recorded on #2465 and #2471.

The `generated-village` stage locates a plains village and verifies that a resident retains its home POI after restart. The `raid-victory` stage loads a small Java 26.3 raid checkpoint with two Easy waves completed. The bot defeats the last wave, including its Ravager, then verifies Hero of the Village before and after restart.

The `raid-active-wave` stage restarts during the first Easy wave, checks that each original raider is restored once, then advances to wave two. [Tracking issue #2179](https://github.com/devmogged/moddedMC-rust/issues/2179)

Nether fixtures check portal travel, Piglin bartering, rod and pearl loot, and Eye of Ender crafting. The bot retains a rod from a generated fortress spawner and a smithing template from a generated bastion treasure chest across restarts. Another fixture throws an Eye, inserts Eyes into the twelve naturally generated stronghold frames, enters the End and checks that the portal and player dimension persist. The End fixtures also compare dragon part damage against Java and check arena movement at simulation distance 3, restart during dragon death, XP, the exit portal, the egg, gateway travel, and Elytra pickup from a generated End ship with Shulkers. The client hits one crystal, restarts the server and reconnects to the same dragon with the crystal still gone.

The `shulker-combat` differential checks that a Shulker acquires a nearby Survival player and hits them with a bullet that damages them and applies Levitation.

The connected scenario keeps one Survival player and one world from the first harvested log through Nether entry, fortress loot, Eye crafting, the stronghold portal, dragon victory, the gateway opened by that victory, and Elytra pickup from an End ship. It restarts after entering the Nether, crafting the Eye, entering the End, taking the gateway and collecting the Elytra. It uses a placed log and Nether frame, supplied tools, fixed waypoints, and controlled encounters. The Eye made from the player's loot completes the generated stronghold portal. The planks crafted from the first log stay in the player's inventory through the final restart.
