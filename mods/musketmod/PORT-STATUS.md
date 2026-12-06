# Musket Mod 1.5.4 native port

Source: ewewukek/mc-musketmod, NeoForge 1.21.1 tag 1.21.1-1.5.4, commit 3b2c268798491182d4da6fdad6a772542d5cfaa4 (MIT). Source license is retained. Original models, textures and audio are not redistributed; vanilla carriers and stock sound aliases are used by default.

Release rechecked 2026-12-02: [original CurseForge project](https://www.curseforge.com/minecraft/mc-mods/ewewukeks-musket-mod/files/all) still lists 1.21.1-NeoForge-1.5.4 as its latest release.

Implemented in code:
- Seven items, five gun durability values, bayonet attributes, nine source recipes, enchantment and gameplay data.
- Source bullet damage tags extend the vanilla projectile, armor stand kill and environmental panic classifications.
- Source enchantment data is complete: all guns have enchantability 14 and extend the vanilla durability tag; native admission registers the per-enchantment tags for Sharpness, Smite and Bane of Arthropods on the bayonet, Knockback on the plain/scoped musket, Flame on the blunderbuss, and Quick Charge on the pistol as supported and primary items. Fire Aspect, Infinity, Looting and Power tags are intentionally empty and add no admission.
- Native weapon/tool components charge one durability for successful melee hits and nonzero-hardness mining, or two for the scoped musket; firing still costs one. Mining uses ordinary item speed and allows creative block breaking.
- Timed reload using source Quick Charge durations (30/27/24/14 ticks), full-inventory cartridge debit on the first completed stage (other hand first), resumable saved stages, Infinity/creative exemptions, persistent loaded state, fluid restrictions and pistol hand arbitration. The staged gun and exact cartridge stack change share a durable archive transaction. Native sound IDs follow the source insertion, ramming, cocking and ready timing (`GunItem.java:340-371`), including resumed stages and Quick Charge; fire IDs distinguish musket, pistol, blunderbuss and Flame blunderbuss. Default aliases use stock sounds.
- Owned native controlled projectiles: view-direction dispersion, per-tick gravity/drag, water attenuation, swept collisions, tagged headshots, nine-pellet blunderbuss, Power/Flame, one wear per shot and smoke/sound feedback. Partial spawn failures discard their carriers before returning.
- Confirmed block collisions use the exact native contact cell and apply upstream tagged no-drop destruction, resource drops or native TNT priming. Projectile-land events follow the confirmed impact after fluid arbitration. Native physical siege actors participate in the damage path.
- Blunderbuss pellet damage is deferred until the end of the world projectile tick: each target receives one summed hit with the last pellet's damage source and up to five seconds of accumulated Flame ignition. Eligible single bullets and deferred pellets ignite after the damage attempt even when damage is rejected, matching `BulletEntity.java:330-344` and `DeferredDamage.java:22-27` (1.5.4).
- Additive vanilla chest loot registration rolls the nine bundled source tables in the original loot context, preserving weighted template and pistol entries and the outpost's two independent ammo rolls with uniform 1–5 cartridge counts.
- Vanilla pillagers and skeleton variants (skeleton, stray, bogged, parched and wither skeleton) roll the source equipment tables during fresh spawn (20% for pillagers and 5% for skeletons outside Easy by default). Easy skeletons do not draw the weapon chance RNG; existing equipment is retained during load, dimension travel and conversion. Type-wide native goals support mobs that later acquire a gun or reload from disk. Pillagers approach within eight blocks and use a 20–39 tick ready delay; skeletons strafe within fifteen blocks and use a 20/40 tick hard/other ready delay and 2/6 degree spread. Both use timed reload without cartridges and drop-compensated aim. The shots reuse the controlled projectile path with the mob as owner, play in the hostile sound category and clear the loaded flag without gun wear or an extra arm swing. The native held stack retains its normal equipment drop chance; no synthetic gun or ammunition drops are added.

Server configuration: edit the upstream-style `key = value` settings in `<server>/config/musketmod/musketmod.txt` and run `/moddedmc reload` as an operator or from the console. The file is created with the 1.5.4 defaults for all 32 saved gameplay keys; missing entries use defaults, and invalid entries fall back independently at startup only. Live reload rejects the entire candidate for invalid values or changes to registered durability, bayonet attributes, base loading stages or duration; those settings need a restart. Gun profiles, Power, range, headshot damage, mob spawn chances and PvP multiplier use the new snapshot after a successful reload. Dispenser settings feed their existing pure rules; scope zoom is loaded for future client support. `alwaysAim` is client-only and not saved by the source configuration.

Successful player shots emit the ten forward-moving poof particles from `GunItem.java:436-445`, including the biased distance, position jitter and distance-dependent velocity. The plume starts at eye height because the host does not expose the dominant arm needed for the hand-specific offset in `GunItem.java:118-129`.

Operators with permission to use the original audio can stage only the release sound definitions, samples and credits from a local 1.5.4 source checkout:

```powershell
python mods/musketmod/stage-audio.py cache/musketmod-1.5.4-src target/musketmod-audio.zip --authorized
scripts/pack-mod.ps1 -Crate musketmod -AssetPack target/musketmod-audio.zip -ReplaceSoundDefinitions assets/musketmod/sounds.json
```

Do not commit or redistribute the staged archive. Audible client verification of the optional pack remains pending.

Additional implemented mechanics:
- Legacy configurations are upgraded to version 4 at startup, replacing only the three obsolete source defaults. Live reload uses the host lifecycle hook and retains the entire previous snapshot on rejection.
- Bullets whose owner is no longer loaded use the carrier itself as the causing entity and the non-player damage multiplier, including deferred pellet damage. Dispensers fire ownerless cartridges using the configured dispenser profile, facing, native atomic cartridge debit, sound and smoke.
- Firearm fluid admission now samples the actual eye-level fluid height for both water and lava, retaining the creative exemption and passing through rejected item use as in the source.
- Resuming at the final cocking stage starts a one-tick use and completes without another cartridge, following `GunItem.java:196-204,365-371`.
- Player and mob reload completion now follow the current Quick Charge timing on each use tick, rather than a duration fixed at start. An interrupted uncommitted player stage remains empty, and a completed first stage still requires an exact cartridge debit. This covers changes to the live Quick Charge reduction during a held reload.
- Native projectile cues use the 1.5.4 fly-by and water-hit sound identifiers. A dry, unobstructed tick sends each eligible non-owner player a cue at the projection of their eyes onto the movement segment; a new water surface contact broadcasts the attenuated water-hit cue. The per-pellet cosmetic roll and pitch ranges follow the release without consuming gameplay randomness.
- Projectile damage uses the host's effective PvP and friendly-fire query and the configured PvP multiplier; non-PvP damage uses native team admission. The shared impact path now also applies the configured mob multiplier for non-player owners against either player or non-player targets (`BulletEntity.java:308-343`, 1.5.4).
- Swept water entry uses the host's actual fluid surface clip and applies fractional-tick drag, extinguishing and energy attenuation. Lava is a confirmed block impact at its exact clipped cell when it precedes the native solid or entity contact, including projectile-land and tagged block effects. Initial water contact scans the source bullet's 0.5-block bounding box against native fluid heights, including neighboring cells.
- Previous-frame hitbox fallback uses the current nearby entity query and translates missed boxes using native previous positions; terrain and nearer native hits still occlude the fallback. Owner clearance uses the native vehicle-group predicate, and ordinary pickable nonliving entities participate through a current-box fallback.

Remaining parity:
- Exact previous-frame multipart hit regions and uninflated native swept contact, permission-aware tagged block changes, native block-specific projectile callbacks after fluid arbitration, and native combat/dispenser random streams require host support.
- Scoped zoom, client-local projectile particles and block-material impact audio, pillager charging and holding poses, cocking animation, and client model predicates remain incomplete. Fly-by and water-hit sounds are routed by the server rather than the source client's local simulation.
- Live projectile state is process-local, not restart-persistent. Firing and ammo mutation are not a durable cross-world transaction. The host owns the controlled carrier lifecycle.
- Native enchantment admission covers the bundled source tags; runtime changes to the independent gun enchantment tags and promotion of vanilla supported-only datapack additions to primary admission remain incomplete (see HOST-REQUIREMENTS.md).

Runtime validation: tests/scenarios/musketmod-reload-fire.txt plus moved regression scenarios are supplied for the coordinator. tests/scenarios/musketmod-mob-guns.txt exercises native reload and fire on a manually equipped pillager and skeleton, including no ammo and no wear. Mob regression tests cover spawn chances/reasons, goal timing and spread, held-stack state, interrupted use and sound routing. No server, pack or scenario run in this worker.

### Scoped camera

Hold the rebindable Aim through scope key (default Z) with a loaded scoped musket in the main hand to apply the configured zoom. Releasing the key clears the lease. The companion applies the lease only in first person. This port uses a separate aim key and still needs the release's combined use/attack gesture, recoil and item posing. Check the lease by switching weapons, opening a screen and changing perspectives.
