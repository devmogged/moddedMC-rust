# Capsid sided intake: Alex's Mobs 1.22.9

[Release TileEntityCapsid](https://github.com/AlexModGuy/AlexsMobs/blob/4733c6f/src/main/java/com/github/alexthe666/alexsmobs/tileentity/TileEntityCapsid.java#L225-L338) exposes one insertable slot through both sided wrappers and never offers it for sided extraction. Its [manual BlockCapsid branch](https://github.com/AlexModGuy/AlexsMobs/blob/4733c6f/src/main/java/com/github/alexthe666/alexsmobs/block/BlockCapsid.java#L69-L94) is separate. NeoForge 47.1.65's `SidedInvWrapper` (verified source SHA-256 `174c891979382c87266d59e62dda1efa9a28427f67265bd001b338ec933244ed`) admits a matching stack up to its entire free capacity, compares tag and capability data, and returns a remainder if the limit would be exceeded.

Reuse the inspected Capsid lift admission logic for the native one-item offer. Do not modify manual player semantics, combine unlike entire saved payloads, or accept a false component/damage comparison. For a real native hopper callback, use the existing `HopperTransfer` / ticking mixed item transaction pattern (also used by the stock [smithing automation](../../create-more-recipes/src/smithing_runtime/automation.rs)): the exact native slot debit and the replacement Capsid are one decision. Simulation does not mutate. An unavailable or stale transaction does not fall back to independently updating the Capsid.

The first exact [intake scenario](../../../tests/scenarios/w1-alexs-mobs-capsid-hopper-intake.txt) on `8a80f1a6` archive `54f9e585f1e9eaca99ed304062291e9276f4015df24a4537561f093de5872e86`, released compatible `b44b8b55`/`2c3cf3e7`, passed the empty-receiver control. The old runtime refused the last matching unit (source one, target two); it incorrectly took the different-tag unit and increased the other target to two under the old tag. Raw retained log SHA-256 `f9f248a8605684096cca2f6a224122dd574fad09837ff12f711db5449f823dd9`. The fixture uses lateral hoppers and separates a normal restart from a fresh transfer attempt, so it does not claim autonomous lift into an upper vanilla/Forge container, dropper verification, injected-crash recovery, art, or the Eye/rod recipe.

## First completed fixed run

On exact draft source `0207d91e674194032013a0e05b8bac6b0f741577` (not a speculative main merge), a locked offline mod-only build passed **45/45** unit tests and strict Clippy. One freshly staged Java-only loopback world (seed 23410, simulation distance 4) on released `b44b8b55aeb14bdba4b1f1689ca9681ce610ffcd` / Pumpkin `2c3cf3e7c417c74d7dc4890f304fb7a3cf42ba38` then passed the same fixture with two boots, 37 successful checks, and exit zero. Both sides of the matching 2+1 transfer, the unlike markers, and the tagged emerald were observed after the first tick sprint, after save/stop/boot, and after another sprint. There were no ground item drops in the checked radius. Both boots still emitted the missing-asset placeholder warning.

The first candidate command stopped **before any server started** because its new run directory did not yet contain the guarded TOML; no candidate gameplay was observed in that command. The next command copied that exact template, passed the wrapper's dry run, and ran the unchanged package/fixture. No failed gameplay result was discarded.

| Evidence | SHA-256 |
| --- | --- |
| Fixture | `0f41de967596ee4ea295dfa4356b3a29fb32a44a5192703fc9a854ab3e0a2963` |
| Fixed `.mmc` | `3bddacff00a65509e3a1f8b784f8ddc12e12c870bbf8832e959d0d88a10f88bd` |
| Embedded Linux library | `6e20716465d792eb7838695f8cf77d661463092f9ed4e29645412a717f502e5d` |
| Released `pack-dev` | `6d3902b2b35c62649deec22a011cdf6af1dfd4a9f6660af833ee1a4d983fc627` |
| Released `moddedmc-bot` | `7956383ed0f19e8c9ed94733f31cb0f927a977a80fc349e6f7959e924d5f500c` |
| Immutable Java-only startup config | `51e1efcf45cdf85a4a27404334d808543a8421fca30f800887e320486a1755ac` |
| First setup-only failure | `dd160b2d42e4884bf47580df75f279dbafe405f16f9af93a4463f1d12d53f06d` |
| First live raw scenario log | `d948d1ba16cb35bd8d0f0c7ddc06b9d5b242f9a060061768e86e6a81770ba56c` |
| First live console | `0a1bdb32e31858f5c4003cd9658597f466b112a9aeaa1573dbea19ae24c0eab6` |

Use the locked release-compatible package with `scripts/scenario.ps1` and the linked scenario, one explicit package, `-Port 26267 -Seed 23410 -SimulationDistance 4 -Compression -NoCache -Keep -FailFast`, and a fresh isolated Java-only offline-loopback configuration. PowerShell telemetry and update checks were disabled before launch. This was a compatible released host, not a new host build; no external art was applied. The projected mod-only lock (toolchain unchanged; no package pin changes) SHA-256 was `9d206c2f4b8b954daa1c7c9a8970457cc333056c92a76251f928bf5434af7ea7`; the tracked lock was unchanged.
