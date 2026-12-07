# Musket Mod 1.5.4 native port

Source: ewewukek/mc-musketmod, NeoForge 1.21.1 tag 1.21.1-1.5.4, commit 3b2c268798491182d4da6fdad6a772542d5cfaa4 (MIT). Source license is retained. Original models, textures and audio are not redistributed; vanilla carriers and stock sound aliases are used by default.

Release rechecked 2026-12-06: [original CurseForge project](https://www.curseforge.com/minecraft/mc-mods/ewewukeks-musket-mod/files/all) still lists 1.21.1-NeoForge-1.5.4 as its latest release.

Implemented in code:
- Seven items, five gun durability values, bayonet attributes, nine source recipes, enchantment and gameplay data.
- Source bullet damage tags extend the vanilla projectile, armor stand kill and environmental panic classifications.
- Source enchantment data is complete: all guns have enchantability 14 and extend the vanilla durability tag; native admission registers the per-enchantment tags for Sharpness, Smite and Bane of Arthropods on the bayonet, Knockback on the plain/scoped musket, Flame on the blunderbuss, and Quick Charge on the pistol as supported and primary items. Fire Aspect, Infinity, Looting and Power tags are intentionally empty and add no admission.
- Native weapon/tool components charge one durability for successful melee hits and nonzero-hardness mining, or two for the scoped musket; firing still costs one. Mining uses ordinary item speed and allows creative block breaking.
- Timed reload using source Quick Charge durations (30/27/24/14 ticks), full-inventory cartridge debit on the first completed stage (other hand first), resumable saved stages, Infinity/creative exemptions, persistent loaded state, fluid restrictions and pistol hand arbitration. The staged gun and exact cartridge stack change share a durable archive transaction. Concurrent reloads serialize the counter read and commit so each player spends their own cartridge. Native sound IDs follow the source insertion, ramming, cocking and ready timing (`GunItem.java:340-371`), including resumed stages and Quick Charge; fire IDs distinguish musket, pistol, blunderbuss and Flame blunderbuss. Default aliases use stock sounds.
- Owned native controlled projectiles: view-direction dispersion, per-tick gravity/drag, water attenuation, swept collisions, tagged headshots, nine-pellet blunderbuss, Power/Flame, one wear per shot and smoke/sound feedback. Partial spawn failures discard their carriers before returning.
- Confirmed block collisions use the exact native contact cell and apply upstream tagged no-drop destruction, resource drops or native TNT priming. Native block callbacks and projectile-land events follow the confirmed impact after fluid arbitration. Tagged removal, drops and TNT priming respect the native projectile owner permissions. Native physical siege actors participate in the damage path.
- Blunderbuss pellet damage is deferred until the end of the world projectile tick: each target receives one summed hit with the last pellet's damage source and up to five seconds of accumulated Flame ignition. Eligible single bullets and deferred pellets ignite after the damage attempt even when damage is rejected, matching `BulletEntity.java:330-344` and `DeferredDamage.java:22-27` (1.5.4).
- Additive vanilla chest loot registration rolls the nine bundled source tables in the original loot context, preserving weighted template and pistol entries and the outpost's two independent ammo rolls with uniform 1–5 cartridge counts.
- Vanilla pillagers and skeleton variants (skeleton, stray, bogged, parched and wither skeleton) roll the source equipment tables during fresh spawn (20% for pillagers and 5% for skeletons outside Easy by default). Easy skeletons do not draw the weapon chance RNG; existing equipment is retained during load, dimension travel and conversion. Type-wide native goals support mobs that later acquire a gun or reload from disk. Pillagers approach within eight blocks and use a 20–39 tick ready delay; skeletons strafe within fifteen blocks and use a 20/40 tick hard/other ready delay and 2/6 degree spread. Both use timed reload without cartridges and drop-compensated aim. The shots reuse the controlled projectile path with the mob as owner, play in the hostile sound category and clear the loaded flag without gun wear or an extra arm swing. The native held stack retains its normal equipment drop chance; no synthetic gun or ammunition drops are added.

Server configuration: edit the upstream-style `key = value` settings in `<server>/config/musketmod/musketmod.txt` and run `/moddedmc reload` as an operator or from the console. The file is created with the 1.5.4 defaults for all 32 saved gameplay keys; missing entries use defaults, and invalid entries fall back independently at startup only. Live reload rejects the entire candidate for invalid values or changes to registered durability, bayonet attributes, base loading stages or duration; those settings need a restart. Gun profiles, Power, range, headshot damage, mob spawn chances and PvP multiplier use the new snapshot after a successful reload. Dispenser settings feed their existing pure rules. Newly issued guns carry the server's registered client presentation defaults. The companion accepts optional `scopeZoom` and `alwaysAim` overrides in its local `config/musketmod.properties`.

Successful player shots emit the ten forward-moving poof particles from `GunItem.java:436-445`, including the biased distance, position jitter and distance-dependent velocity. The plume follows the live dominant arm and chosen hand, with the source's pitch-relative downward offset.

Operators with permission to use the original audio can stage only the release sound definitions, samples and credits from a local 1.5.4 source checkout:

```powershell
python mods/musketmod/stage-audio.py cache/musketmod-1.5.4-src target/musketmod-audio.zip --authorized
scripts/pack-mod.ps1 -Crate musketmod -AssetPack target/musketmod-audio.zip -ReplaceSoundDefinitions assets/musketmod/sounds.json
```

Do not commit or redistribute the staged archive. Audible client verification of the optional pack remains pending.

Additional implemented mechanics:
- Legacy configurations are upgraded to version 4 at startup, replacing only the three obsolete source defaults. Live reload uses the host lifecycle hook and retains the entire previous snapshot on rejection.
- Bullets whose owner is no longer loaded use the carrier itself as the causing entity and the non-player damage multiplier, including deferred pellet damage. Dispensers fire ownerless cartridges using the configured dispenser profile, facing, native world Gaussian and azimuth draws, atomic cartridge debit, sound and smoke.
- Firearm fluid admission now samples the actual eye-level fluid height for both water and lava, retaining the creative exemption and passing through rejected item use as in the source.
- Resuming at the final cocking stage starts a one-tick use and completes without another cartridge, following `GunItem.java:196-204,365-371`.
- Player and mob reload completion now follow the current Quick Charge timing on each use tick, rather than a duration fixed at start. An interrupted uncommitted player stage remains empty, and a completed first stage still requires an exact cartridge debit. This covers changes to the live Quick Charge reduction during a held reload.
- Native projectile cues use the 1.5.4 fly-by and water-hit sound identifiers. A dry, unobstructed tick sends each eligible non-owner player a cue at the projection of their eyes onto the movement segment; a new water surface contact broadcasts the attenuated water-hit cue. The per-pellet cosmetic roll and pitch ranges follow the release without consuming gameplay randomness.
- Projectile damage uses the host's effective PvP and friendly-fire query and the configured PvP multiplier; non-PvP damage uses native team admission. The shared impact path now also applies the configured mob multiplier for non-player owners against either player or non-player targets (`BulletEntity.java:308-343`, 1.5.4).
- Swept water entry uses the host's actual fluid surface clip and applies fractional-tick drag, extinguishing and energy attenuation. Lava is a confirmed block impact at its exact clipped cell when it precedes the native solid or entity contact, including projectile-land and tagged block effects. Initial water contact scans the source bullet's 0.5-block bounding box against native fluid heights, including neighboring cells.
- Native swept contact uses uninflated current hitboxes for pickable entities and damageable native actors. The native fallback tests ordinary boxes at the previous position and exact previous-frame multipart boxes with their saved damage multipliers. Closer current contacts and terrain occlude the fallback. Owner clearance uses the native vehicle-group predicate.
- Gun dispersion and mob combat decisions use native entity RNG. Pillagers draw when choosing a path or ready delay, and skeletons draw when choosing strafe changes or shot spread.
- Controlled carriers save flight, water contact, owner clearance, Flame and cue state. Player trigger pulls journal the gun stack and complete pellet batch together. Mob and dispenser flight uses native entity saves.

## Client presentation

- Holding Use through reload keeps the gun ready until the next press. Hold Use with a ready scoped musket in first person to enter the scope. Press Attack while scoped to fire through the ordinary server item-use path. The companion applies scope FOV, recoil, scope sounds and slow movement while aiming.
- The companion recognizes loaded, loading and aiming states for all five guns. It renders the first-person reload and cocking motion and applies charging and holding arm poses to pillagers and skeletons, including a gun held in the off hand. Bundled models use stock item textures.
- Confirmed block impacts generate block-state debris and material break sounds, with a lava droplet for Flame. Water entry adds splash particles and submerged movement adds bubbles. Fly-by and water-hit sounds follow the authoritative server collision path. The client renders the resulting vanilla particle and sound packets.

## Issue #191 verification

1. Previous-frame and multipart hits use native collision history. The [block impact scenario](../../tests/scenarios/musketmod-block-impact.txt) checks a near miss, glass debris and the material break sound.
2. Native combat RNG drives the mob gun goals. The [mob gun scenario](../../tests/scenarios/musketmod-mob-guns.txt) exercises pillager and skeleton reload and firing, including an offhand pistol.
3. Player launches use a journaled batch. An empty replacement requires one item at its final point of durability. The [recovery scenario](../../tests/scenarios/musketmod-projectile-recovery.txt) checks rollback before commit, a recovered impact after commit, and exactly one wear across a second restart.
4. Enchantment admission uses the effective item tags. The [enchantment scenario](../../tests/scenarios/musketmod-enchantment-tags.txt) swaps Quick Charge admission from the pistol to the musket and back through datapack reload.
5. The [26.3 client scenario](../../tests/client/musketmod-reload-and-scope.txt) checks a held reload, a fresh trigger press, a scoped shot, sound playback, impact particles and one point of wear. It captures the reload and scope overlay for review.
6. The [multiplayer reload scenario](../../tests/scenarios/musketmod-reload-multiplayer.txt) starts both reloads before either completes and checks that each player receives a loaded gun and spends one cartridge.

Round 3 restored live enchantment admission in Pumpkin's generated gameplay entry points. All 133 `pumpkin-data` library tests passed, including the Quick Charge rule addition and removal through the native admission methods. Strict Musket Mod lint and 71 Rust tests passed after the multiplayer reload fix. The two multiplayer comparison reruns each recorded one cartridge spent per player. The integrated build and graphical acceptance run are pending.

The takeover integrated `origin/main` at `77465b068` in server commit `d21a705dc`, retaining Pumpkin `858d356f7`, which includes both the main engine gitlink and the generated enchantment admission fix `7ed88ac95`. Formatting checks for the root, engine and Pumpkin workspaces, the ABI index check and the scenario runner self-test passed on this integration. The earlier comparison pack is not evidence for the integrated engine: the live enchantment-tag swap must be rerun with a freshly built server and matching Musket Mod artifact. The previous graphical run timed out during client startup; reload and scope presentation remain unverified in a real client.

## Real-client verification pending

1. Review the scope overlay, FOV, movement and recoil. Repeat in third person, underwater and with the opposite dominant arm.
2. Compare the five guns' loading, ready and aiming models and their ramrod and cocking animations. Interrupt and resume a reload, repeat with Quick Charge III, then check a bayonet swing and the offhand pistol.
3. Watch armed pillagers and skeletons approach, reload and fire with their main and off hands. Check the pose transitions and muzzle origin.
4. Fire across another player's view, into water, and at glass and stone. Check fly-by and entry sounds, bubbles, debris matching each surface and distinct impact sounds. Repeat with Flame and the optional authorized audio pack if available.

### Scoped camera

Hold Use with a loaded scoped musket in first person and press Attack to fire. The companion applies zoom, scope sounds, slower movement and recoil. The optional rebindable Aim through scope key (default Z) also provides first-person zoom with a loaded gun in the main hand. Releasing that key clears its zoom lease. Check the lease by switching weapons, opening a screen and changing perspectives; review remaining item poses and visual acceptance against the release.
