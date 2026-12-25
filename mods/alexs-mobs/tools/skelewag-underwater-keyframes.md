# Skelewag: underwater stab and slash keyframes

Pinned Alex's Mobs 1.22.9 [`EntitySkelewag.java`](https://github.com/AlexModGuy/AlexsMobs/blob/4733c6f994a3aaa266168045c3dba7d69018d471/src/main/java/com/github/alexthe666/alexsmobs/entity/EntitySkelewag.java#L143-L157), source blob `f34d34981223506f31e951566f8526380717acf0`. The direct stab uses base attack damage at animation tick 7. The 25-tick slash checks ticks 5, 10, 15 and 20, and applies half damage to eligible living entities in the target's expanded bounding box; passengers and allies are exempt. The native test below covers the first slash keyframe and a direct passenger, not all four pulses or every ally/vehicle relation.

The existing `skelewag.rs` blob `3728c2057a3adb0674af689cd6c07c720e4cfd31` supplies the callbacks. No runtime, importer or engine edits are needed for this receipt.

## Native receipt

**First run passed: 20 checks, one clean boot, exit 0.** Only Alex's Mobs on a fresh, private Java-loopback world, seed 23410, simulation distance 4. No runtime spawns, random block ticks, Bedrock authentication/listener, NetherNet, telemetry or updates. No upstream server or graphical client.

Two separate submerged specimens start one tick before their tested keyframes. The fixture seeds the animation state to remove selection randomness but does not set an attack target. The designated pigs deal one actual mob-attack damage each to establish revenge. Both loaded Skelewag identities, starting health of every pig and the in-area mounted passenger are checked independently. The two specimens reach the exact keyframes with no previous damage; one additional native tick applies:

| Keyframe | Designated target | Adjacent non-target | Outside sweep | In-area rider |
| --- | --- | --- | --- | --- |
| Stab tick 7 | 10 → 7 | 10 → 10 | — | — |
| Slash tick 5 | 10 → 8.5 | 10 → 8.5 | 10 → 10 | 10 → 10, still mounted |

The slash bystander is beyond an attacker-centered two-block expansion but within the target-centered expansion. The fixture uses NoAI to isolate damage along the existing callback; it does not prove spontaneous charge/attack selection, the complete pulse cadence through invulnerability, independent occlusion, knockback vectors, spawn/rider probabilities, dry dismount, save/reload of an active attack or animation rendering.

Build/runtime provenance:
- Runtime code exactly `92092ed847c8a2a1250d44a400dc6ddd5e80bcd2`; the intervening `58e5ba9bf87011466519886b135503a73172b063` adds only a scenario and note. Reused sealed package `74d6bfb36c6b8531ec2c789b2978e67f0f818e8b7b02aa2b7261407ccf398f04`.
- First-party compatible released Linux pair `b44b8b55aeb14bdba4b1f1689ca9681ce610ffcd`, pinned engine `2c3cf3e7c417c74d7dc4890f304fb7a3cf42ba38`; not a host built from the draft.
- `pack-dev` SHA-256 `6d3902b2b35c62649deec22a011cdf6af1dfd4a9f6660af833ee1a4d983fc627`; `moddedmc-bot` SHA-256 `7956383ed0f19e8c9ed94733f31cb0f927a977a80fc349e6f7959e924d5f500c`.
- Scenario SHA-256 `8b2aa38f63ca35ba3d3cbf445e390f254197a6d0ed1d76eab3e2ab80df3d6777`, raw log `c9a318bbcaa193915b4e46b2f7411ef85904eff6a8e5dd8f2d230a46ec6e6da7`, console receipt `d04e8ba914ce70624e90ecde3c04f9c62ab02111a56599c6a6af982661105af4`.

Replay `tests/scenarios/w1-alexs-mobs-skelewag-underwater-keyframes.txt` with `scripts/scenario.ps1`, the verified pair and the matching mod-only archive. Use a fresh isolated `-RunDir`, `-Seed 23410 -SimulationDistance 4 -Compression -RequiredMmcCount 1 -NoCache -Keep -FailFast`, and the Java-only loopback settings above. No logs, test worlds or compiled artifacts are checked in.

## Stab direction: before and after

The [1.22.9 stab](https://github.com/AlexModGuy/AlexsMobs/blob/4733c6f994a3aaa266168045c3dba7d69018d471/src/main/java/com/github/alexthe666/alexsmobs/entity/EntitySkelewag.java#L143-L150) passes the target position minus the fish position to vanilla knockback. Vanilla subtracts that direction. This first pulls the target toward the fish; ordinary hit damage then supplies its usual outward impulse. The old port accidentally added both impulses in the same direction.

[The mirrored test](../../../tests/scenarios/alexs-mobs-skelewag-stab-motion.txt) measures actual horizontal velocity after a real damage event and the tick-7 stab. It never writes target motion. A pig two blocks east of the fish started at rest: the old package sent it **+0.9** east; the fixed package sent it **−0.1** west. A pig two blocks west got the opposite result (**+0.1** east). Full resistance produced zero motion, and all three pigs took exactly three damage. The two unresisted values are rounded here; the console reported ±0.09999999999999998.

The new fixture passed 17 checks. The previous keyframe/sweep fixture passed 19 and the spontaneous-charge regression passed 14 on the same packaged native mod. Host and bot: official Linux build from `db18e26a`, engine `e6802932`. Native mod SHA-256: `8c84d0f51dbf7323633c15296cf7e0ee544a64f4493010aa617a146f7d4699b4`. The exact release source and real native behavior are verified; this is not an original Java-server replay, graphical test, or proof of the separate unforced route out of water.

## Water pushes are not swimming

The [release mob](https://github.com/AlexModGuy/AlexsMobs/blob/4733c6f994a3aaa266168045c3dba7d69018d471/src/main/java/com/github/alexthe666/alexsmobs/entity/EntitySkelewag.java#L187-L193) opts out of passive fluid pushes. Don't try to prove parity by washing it onto shore. Self-propelled movement across a shoreline is a separate question.

The [flow scenario](../../../tests/scenarios/alexs-mobs-skelewag-flow-immunity.txt) starts a Skelewag and a vanilla pig in identical eastbound currents, and a second Skelewag in still water. Voluntary walking speed is zero; the game runs 30 ticks without writing their motion. All three start at X=1028.5. Before registration of the original fluid rule, the current pushed the fish to X=1031.40244. After the fix, it stays at 1028.5. The pig reaches 1030.27291 on both builds and the still-water fish stays put. Official Linux host/bot from `db18e26a`, engine `e6802932`; fixed private native package SHA-256 `a39a015864b66abdd6b868aa512f0aafea2a402a4fac4d55b942c2022e2385aa`. This tests a real water flow, not AI navigation, a Java replay, dry dismount behavior or rendering.

## A real route from water to a dry bank

[The flat-bank scenario](../../../tests/scenarios/alexs-mobs-skelewag-unforced-bank.txt) starts two unmounted Skelewags in still water beside separate dry lanes. Each starts eight blocks from a stationary animal. One lane has a dolphin and the other a pig. Neither fish is moved after spawn, nobody injects damage or a target, and no flowing water or elevated drop carries the fish.

The hunter started at (1027,184,1028), independently selected the attack goal and planned to (1035,184,1028), the dolphin's dry location. It crossed past the pressure-plate water barrier, stood in air over stone, and its land progress reached 5. The dolphin lost health and its actual attacker was this Skelewag. The other lane's pig remained at 10 health. The final scenario passed 14 checks using the same private native package as the furnace receipt (`fd2d95ee`) with the official `db18e26a` Linux host. This proves an unforced, flat, prey-directed exit. It does not prove passive beaching, climbing a higher bank, or pursuit while carrying a rider. A separate trial started with a pig mounted and did not witness the expected attack route; it is not a combined rider pass.

## Mounted pursuit and ejection on the same shore

The [1.22.9 attack goal](https://github.com/AlexModGuy/AlexsMobs/blob/4733c6f994a3aaa266168045c3dba7d69018d471/src/main/java/com/github/alexthe666/alexsmobs/entity/EntitySkelewag.java) calls navigation directly but declares no MOVE control. Its default tick cadence is reduced; stopping the goal clears charging without stopping navigation. The previous port requested MOVE and stopped navigation. A controlling passenger could prevent the fish from completing its own route. The swimming goal still owns MOVE.

In the [mounted scenario](../../../tests/scenarios/alexs-mobs-skelewag-mounted-bank.txt), a Drowned starts on a tagged Skelewag in still water. The fish chooses its dolphin prey, paths onto an ordinary dry stone bank, actually damages it, and reaches land progress 5. The same Drowned is still present but no longer riding. In the same world an untouched pig stays at full health, and a separate Drowned on another Skelewag remains mounted underwater. No target, velocity, damage, wet flag, passenger ejection or land-progress value is injected. The test uses a mounted fixture; it does not establish a natural spawn frequency or prove every shoreline geometry.

The previous native package `ca3dceaa` briefly reported a route in one trial, but did not reach the bank before the deadline. The updated native package `512756543ff0c7b494b50cf73d05e04e09378ed3a2873552bb980551c3cd383f` passed the full 19-check scenario, then repeated it on two independently started midnight worlds. On the same package the unmounted bank (14), free charge (14), underwater keyframes (19), passive current (12), stab knockback (17), and seeded shore-rider checks (28) all passed. Linux host/bot: official `db18e26a`, engine `e6802932`. This is real headless native gameplay, not a Java replay or rendering claim.
