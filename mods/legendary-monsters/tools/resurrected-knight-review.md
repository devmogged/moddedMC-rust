# Resurrected Knight: 2.2.4 port review

Source: [Legendary Monsters 2.2.4](https://modrinth.com/mod/legendary-monsters/version/zkH9rSlF), pinned by the [module lock](../module-lock.json). This is a static read of the pinned release and of the official Minecraft 1.21.1 server scheduler, not a NeoForge gameplay recording. The port's [synthetic structure fixture](../../../tests/scenarios/legendary-monsters-resurrected-knight-wake.txt) exercises wake and incoming damage; separate idle-heal fixtures isolate progression.

## Solo goal timing

The registered owner is `ResurrectedKnightEntity` under `AnimatedMonster/Mobs/CollapsedKingdom/ResurrectedKnight`. Its tick calls `IAnimatedMiniBoss.tick` before `UpdateWithAttack`. `IAnimatedMonster.tick` increments `attackTicks` after the normal monster tick; setting an attack state resets the counter.

| State | Release contract | Port status |
| --- | --- | --- |
| 3 | `RSStabGoal`: live target strictly inside six blocks, idle and no attack delay, then a 25% roll and the Knight's animation, attack and synergy guards. Save target position at frame 8, dash and play the stab sound at 15, attack at 18. | Unported |
| 7 | A successful gambit or the solo branch can enter this state. It retains the 8/15/18 sequence but uses the non-gambit attack. The state goal accepts up to its nominal frame 47 and can enter the alert state afterward. | Unported |
| 12 | Alternative state after the first stab. The state goal accepts up to frame 30. It has no hit in `UpdateWithAttack`. | Unported |
| 4/5 | Separate lateral moves, not slashes. Each maintains vertical velocity and applies opposite horizontal motion at frame 3. The start rolls (20%/25%) are separate from the strict five-block range check. | Unported |
| 6 | Forward step requires a live synchronized Beheaded Knight within ten blocks, as well as the release's range and synergy gates. | Unported |

Do not drop the first stab's hit because `MathUtils.toTicks(0.88f)` truncates to 17. A normal vanilla `Mob.serverAiStep` checks full goal cleanup on alternating ticks, whereas the attack frame advances on every entity tick. For an uninterrupted state 3 that starts on a full selector tick, frame 17 reaches the update after cleanup checked frame 16. The next tick emits frame 18 without cleanup. The following full tick can stop state 3. States 7 and 12 use an inclusive limit and in the same uninterrupted schedule emit through frames 48 and 32. This trace used the official server's nested JAR SHA-256 `c301de10f575027d13eac18c7f34409d60648cf56a35d566aa1f530ff617840a` and mappings SHA-1 `03f8985492bda0afc0898465341eb0acef35f570`.

## Remaining gameplay dependency

After a successful state 3 hit, `EntityUtil.cancelBuffs` operates on players only. The pinned release defaults enable both branches: interrupt active food with a 20-tick item cooldown, and replace Resistance above amplifier 1 with amplifier 0 at the remaining duration. The existing `equipment.stop_living_use` [explicitly excludes player entities](../../../api/src/equipment.rs), and `disable_active_shield` is not a substitute. Verify that the player can no longer finish consuming the food, the correct item is cooled down, and Resistance I retains the original remaining duration before treating a native gambit as complete.

Direct inspection of the pinned release shows four callers: straight and side attacks on Beheaded, and the gambit straight attack and side attack on Resurrected. Resurrected’s ordinary straight attack does not call the helper. The food branch checks `BossesCancelEating`, gives the active item a 20-tick cooldown, then calls `Player.stopUsingItem()`. The independent `BossesReduceResistanceEffect` branch removes and recreates Resistance only above amplifier 1, preserving the remaining duration but not copying custom display flags. These are source observations, not native combat results.

The [standalone player-use fixture](../../../tests/scenarios/host-player-use-cancel.txt) passed on the [exact hosted candidate](https://github.com/devmogged/moddedMC-rust/actions/runs/51847090891/job/160291465964): both hands, stale and wrong-hand requests, cooldown groups, stack counts after the full use window, and uninterrupted food and non-food controls. It exercises the native `player_use_cancel` operation directly, not a Knight causing a hit or a Resistance change. The importer’s direct `Player.stopUsingItem()V` hint is likewise for manual review, not automatic attack binding.

The egg remains unbound. Natural structure spawning, attack selection, the duo, drop parity and graphical acceptance are still open. No original template or game asset is included in this note or the synthetic fixture.

## Beheaded Knight companion case

The pinned release registers a separate 195-HP `BeheadedKnightEntity`. Its
priority-0 `IAttackGoal` uses states 8 → 9 → 0, window 45, look cutoff 0, and
range 10.0. The same exact constructor on Resurrected uses 9 → 10 → 0. The
existing `port_goals.extract` reports both rows as custom/unsupported (18 total
Beheaded goal declarations, 19 Resurrected); the importer does not turn the
literal constructor into inferred combat.

`BeheadedKnightEntity.addAdditionalSaveData` and `readAdditionalSaveData`
preserve `is_Sleep` and `texture_variant`, including while the wake goal is
active. The shared native adapter retains the existing `LMR\x01` bytes for
Resurrected and uses a different `LMB\x01` prefix and three new goal keys for
Beheaded. Both awake defenses use the inherited default 21 damage cap,
refuse fall damage and refuse damage at an active target height delta of
±4 or beyond; bypass-tagged damage is uncapped once those guards pass. The
Beheaded sleep callback also refuses an incoming effect, matching its
`canBeAffected` and `addEffect` overrides. These checks do not port other
inherited reactions such as terrain breaking.

Regenerate or verify both independently authored fixtures with
`python3 tests/fixtures/legendary-resurrected-knight/generate.py` and
`python3 tests/fixtures/legendary-resurrected-knight/generate.py --knight beheaded`.
The [Beheaded Knight scenario](../../../tests/scenarios/legendary-monsters-beheaded-knight-wake.txt)
uses seed 42, first proves the registered entity and platform, then observes
sleep, wake, effect/damage gates and data across a clean restart. The old
Resurrected fixture remains unchanged. Neither knight's egg is bound; their
other solo attacks, linked duo, natural structure generation, full death/drop
lifecycle, settings beyond the tested defaults and graphics remain open.

## Shared natural healing

Both Knights call the release's inherited `IAnimatedMiniBoss.tick` before
their own attacks. `regainHealthWithoutTarget(20, 15)` resets an unsaved
60-tick clock while a target exists. Only targetless attack-state-zero
ticks consume that clock; once it reaches zero, the release's age-mod-15
check can heal 20 HP even in a later non-idle frame. The constructor starts
a fresh clock; neither Knight saves progress.

The existing importer now requires an explicit owner, unique literal display
key, exact Boolean factory and reviewed default for this selected NeoForge
leaf. Check it using `python3 scripts/port_settings.py <2.2.4.jar> --port
mods/legendary-monsters --check`, on the exact JAR SHA-256 in the module
lock. The generated default is enabled. The native port also accepts an optional
`knight_idle_healing.txt` in Legendary Monsters' own mod data directory
(`moddedmc_api::data_dir()`), read at registration before content is staged:

```text
allow_boss_nature_heal = false
```

Omitting the file or selecting `true` retains the generated release default.
Only the two Knights' inherited natural-healing clock is gated; this does not
change Colossus, attack behavior, the separate home-return default or saved
entity fields. Blank and comment lines are supported. Malformed or duplicate declarations,
unknown keys, a linked config file or oversized input are rejected at registration. The setting is
startup-only, not a live editor or a general NeoForge config parser. Synthetic
unit tests check the default, opt-out and retained clock; no alternate-value
live gameplay or full config parity is claimed.

Tests: [Beheaded](../../../tests/scenarios/legendary-monsters-beheaded-knight-idle-heal.txt)
and [Resurrected](../../../tests/scenarios/legendary-monsters-resurrected-knight-idle-heal.txt)
use the original synthetic structures at seed 42. Their state and Health
checks isolate sleeping, engagement, a target-free heal, and a clean
restart. The Beheaded scenario keeps the watcher outside uppercut range during the
engagement so the player survives to test the transition to idle.

## Beheaded uppercut

The first priority-1 attack in `BeheadedKnightEntity.registerGoals` uses
`IAttackGoal` state 2. An awake Knight needs a live target strictly inside
5.5 blocks and a roll below 16%. The uppercut cooldown is zero. A live
Resurrected partner within ten blocks suppresses this attack once its
300-tick synergy cooldown expires. The partner's state-3 stab and the
synergy attack that resets the cooldown remain open.

The Knight tracks for 15 ticks, swings and dashes at frame 15, then checks
the offset 220-degree arc at frame 18. The default hit deals 17 damage
before mitigation. The [restart scenario](../../../tests/scenarios/legendary-monsters-beheaded-knight-uppercut.txt)
saves between the swing and hit and checks that the next hit requires a
fresh windup. Only the sleep flag and texture variant enter the Knight's
nine-byte record. The [partner scenario](../../../tests/scenarios/legendary-monsters-beheaded-knight-partner.txt)
compares ten blocks with 10.5 after the initial cooldown.

The [counterplay scenario](../../../tests/scenarios/legendary-monsters-beheaded-knight-counterplay.txt)
checks a shield block, interrupted food, reduced Resistance, and victims
on opposite sides. With `MODDEDMC_BOT_CAPTURE=1`, its packet fence also
records the shield and golden apple cooldowns (100 and 20 ticks).
The sweep particle, client presentation and nondefault damage and buff
settings remain outside these server checks.

## Shared home return

Both Knights delegate spawn setup, read/save and ticking to the base mini-boss.
Its stored source home fields are `posX`, `posY`, and `posZ`. None of the four
Knight-owned records in the two relevant 2.2.4 Collapsed Kingdom templates
has those fields, so their newly placed block is the starting home. Native
structure initialization records that block under a separate Knight data key,
keeping both legacy nine-byte sleep/variant records. An older native save with
no home key starts at its first observed block; the original block cannot be
reconstructed for a mob already moved in that save. Bad existing home data is
not silently replaced. No external Java save conversion is claimed.

A target resets inactivity to 260; targetless ticks decrement both before and
after the distance sample. At a distance of at least 15 blocks to the center
of the home block, once inactivity expires, a separate 100-tick return delay
counts down and teleports to the block's feet using the current rotation.
Near ticks pause the return delay; reacquiring a target resets inactivity, not
the partial return delay. Save/reload retains the anchor, not either countdown.
Both Knights use the existing native teleport interface and the generated true
default for `Allow Bosses and Mini Bosses teleport back to their spawn Position`.
This does not add live config support or change the Colossus's behavior.

The [Beheaded home-return scenario](../../../tests/scenarios/legendary-monsters-beheaded-knight-home.txt)
uses the authored platform and confirms actual entity ticks using an independent
effect countdown. Its controls separate an active target, 14 blocks and 16
blocks, the 99/100-tick return deadline, and a fresh countdown on cold reload
with the exact same recorded anchor.

## Death boundary and source loot

The 2.2.4 Knights call the inherited `die` before setting their own rendered
state (Beheaded 5, Resurrected 8). Each `tickDeath` increments its own counter
and removes the entity at equality: Beheaded 60 ticks, Resurrected 100, then
emits the source game event. The existing native health interface supplies
the removal timer; neither the animation pose nor game-event ordering is
claimed. The exact pinned entity loot JSON was independently compared with
the native data (identical parsed contents). Both always include one metal
debris; Beheaded adds one key blade and Resurrected one key ring.

The [Beheaded](../../../tests/scenarios/legendary-monsters-beheaded-knight-death.txt)
and [Resurrected](../../../tests/scenarios/legendary-monsters-resurrected-knight-death.txt)
synthetic scenarios check health zero while the carrier is still present, an
independent pig effect clock, the distinct N−1/N removal deadline, both exact
loot stacks, no other Knight key part and no default skeleton bone/coal. They
do not check client rendering, drop timing within the death animation, XP or
other environments. Neither egg is made spawnable by this work.

This receipt is pinned to JAR SHA-256
`5a659453d7f439f36a1cdf0cb74eb29cfa98d2b6c693424157e2b67ecb16e136`.
The exact methods are `BeheadedKnight.BeheadedKnightEntity.tickDeath()V` and
`ResurrectedKnight.ResurrectedKnightEntity.tickDeath()V` under
`net.miauczel.legendary_monsters.entity.AnimatedMonster.Mobs.CollapsedKingdom`.
They inherit their Java death method through several classes. The existing
`--hooks --select '*tickDeath*'` scan has no matching direct catalog
overrides; no stale `hook-checks.json` links are added. The reviewed native
route is `moddedmc:mobs.on_death` to
`moddedmc:mob_health.set_death_animation_ticks`, using the existing
optional interface when present.

For an asset-free source review, run `python3 -B mods/legendary-monsters/tools/knight_hook_receipt.py`. It checks the release pin, mechanics gap, SDK/native source seam and ordered 59→60 / 99→100 scenario and loot witnesses. The JSON is `reviewed_static` with `importer_visibility: unobserved` and `runnable_actions: false`; it is not `--hooks` discovery, an inherited-class inference, a `port_plan` binding, or live evidence. It leaves disabled, client-only, and ambiguous stock triage untouched.

Select the tests explicitly through the importer, using a known package and
a separately verified compatible test host:

```sh
python3 scripts/port_batch.py <2.2.4.jar> --port-dir mods/legendary-monsters \
  --verify-actions <known-package-directory> \
  --scenario legendary-monsters-beheaded-knight-death \
  --scenario legendary-monsters-resurrected-knight-death
```

An explicit selection is not a native pass or a new generic extractor.
