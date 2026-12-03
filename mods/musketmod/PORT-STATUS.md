# Musket Mod 1.5.4 native port

Source: ewewukek/mc-musketmod, NeoForge 1.21.1 tag 1.21.1-1.5.4, commit 3b2c268798491182d4da6fdad6a772542d5cfaa4 (MIT). Source license is retained. Original models, textures and audio are not redistributed; vanilla carriers and stock sound effects are used.

Release rechecked 2026-12-02: [original CurseForge project](https://www.curseforge.com/minecraft/mc-mods/ewewukeks-musket-mod/files/all) still lists 1.21.1-NeoForge-1.5.4 as its latest release.

Implemented in code:
- Seven items, five gun durability values, bayonet attributes, nine source recipes, enchantment and gameplay data.
- Source enchantment data is complete: all guns have enchantability 14 and extend the vanilla durability tag; the per-enchantment tags admit Sharpness, Smite and Bane of Arthropods on the bayonet, Knockback on the plain/scoped musket, Flame on the blunderbuss, and Quick Charge on the pistol. Fire Aspect, Infinity, Looting and Power tags are intentionally empty. These are data-level additions; table/anvil admission still needs native host integration.
- Native weapon/tool components charge one durability for successful melee hits and nonzero-hardness mining, or two for the scoped musket; firing still costs one. Mining uses ordinary item speed and allows creative block breaking.
- Timed reload using source Quick Charge durations (30/27/24/14 ticks), offhand cartridge debit, Infinity/creative exemptions, persistent loaded state, fluid restrictions and pistol hand arbitration.
- Owned native controlled projectiles: view-direction dispersion, per-tick gravity/drag, water attenuation, swept collisions, tagged headshots, nine-pellet blunderbuss, Power/Flame, one wear per shot and smoke/sound feedback. Partial spawn failures discard their carriers before returning.
- Confirmed block collisions apply upstream tagged no-drop destruction or resource drops using the existing collider raycast and block destruction interface. TNT priming is still unavailable.
- Blunderbuss pellet damage is deferred until the end of the world projectile tick: each target receives one summed hit with the last pellet's damage source and up to five seconds of accumulated Flame ignition on accepted damage.
- Additive vanilla chest loot registration with source template and pistol probabilities. Two outpost ammo rolls use fixed three cartridges instead of uniform 1–5, preserving the expected count but not the distribution.
- Additive vanilla chest loot registration rolls the nine bundled source tables in the original loot context, preserving weighted template and pistol entries and the outpost's two independent ammo rolls with uniform 1–5 cartridge counts.
- Pure mob gun rules: pillager 20% and non-Easy skeleton 5% equipment table selection, native goal decision logic for approach/strafe/reload/fire and difficulty-dependent spread/delays, and drop-compensated aim. The original equipment tables and dispenser projectile profile are already present. These rules are unit-testable, not registered as live vanilla behavior; see HOST-REQUIREMENTS.md.

Server configuration: edit the upstream-style `key = value` settings in `<server>/config/musketmod/musketmod.txt` and restart. The file is created with the 1.5.4 defaults for all 32 saved gameplay keys; missing or invalid entries fall back independently. The live gun profiles, reload timing, durability, bayonet attributes, Power, range and headshot damage use these settings. Mob equipment and dispenser settings feed their existing pure rules; PvP multiplier and scope zoom are loaded for future host/client support. `alwaysAim` is client-only and not saved by the source configuration.

Remaining parity:
- No elapsed use progress callbacks or full-inventory atomic cartridge debit: partial reloads cancel rather than preserving source stages.
- Player damage uses the native scoreboard friendly-fire admission and the world `minecraft:pvp` gamerule, failing closed if either permission is unavailable. Pumpkin's separate advanced server PvP configuration is not exposed by the mod ABI.
- Swept water entry now applies the source fractional-tick drag, extinguishing and energy attenuation and cancels impacts beyond the shortened reach. Fluid clipping follows Pumpkin's full-cell fluid geometry; exact vanilla fluid surface height and lava entry remain incomplete.
- Previous-frame hitbox fallback, deferred combined pellet damage (separate PR #1195), TNT priming, mob equipment/AI, dispenser cartridges, scoped zoom, source audio and client model predicates remain incomplete.
- Player damage and allied damage are conservatively suppressed because the existing damage ABI does not check PvP/friendly-fire permissions. Mob damage is implemented; server runtime validation is pending.
- Exact water entry, previous-frame hitbox fallback, TNT priming, mob equipment/AI, dispenser cartridges, scoped zoom, source audio and client model predicates remain incomplete.
- Live projectile state is process-local, not restart-persistent. Firing and ammo mutation are not a durable cross-world transaction. The host owns the controlled carrier lifecycle.
- Full enchantment/loot parity remains incomplete. Native enchanting must use resolved supported/primary item tags and the per-enchantment additions instead of static vanilla item IDs; see HOST-REQUIREMENTS.md.
- Source configuration overrides and native enchantment admission remain incomplete. Native enchanting must use resolved supported/primary item tags and the per-enchantment additions instead of static vanilla item IDs; see HOST-REQUIREMENTS.md.

Runtime validation: tests/scenarios/musketmod-reload-fire.txt plus moved regression scenarios are supplied for the coordinator. No server, pack or scenario run in this worker.
