# Resurrected Knight: 2.2.4 port review

Source: [Legendary Monsters 2.2.4](https://modrinth.com/mod/legendary-monsters/version/zkH9rSlF), pinned by the [module lock](../module-lock.json). This is a static read of the pinned release and of the official Minecraft 1.21.1 server scheduler, not a NeoForge gameplay recording. The port's [synthetic structure fixture](../../../tests/scenarios/legendary-monsters-resurrected-knight-wake.txt) exercises wake and incoming damage only.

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

The egg remains unbound. Natural structure spawning, attack selection, the duo, drop parity and graphical acceptance are still open. No original template or game asset is included in this note or the synthetic fixture.
