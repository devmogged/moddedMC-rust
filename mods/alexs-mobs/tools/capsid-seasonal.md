# Capsid seasonal timing and sound

## Release scope

[Alex's Mobs 1.22.9](https://modrinth.com/mod/alexs-mobs/version/1.22.9), pinned Java [Capsid implementation](https://github.com/AlexModGuy/AlexsMobs/blob/4733c6f994a3aaa266168045c3dba7d69018d471/src/main/java/com/github/alexthe666/alexsmobs/tileentity/TileEntityCapsid.java#L107-L126) (blob `b280b9f847b742a9f108a5e89579192592c2109f`).

Only an active recipe can start this event. On its second active tick, April Fools or the normal one-in-100 roll plays the Capsid sound and sets the effective deadline to the larger of the recipe duration and 160. The release converts after exceeding that deadline. The port uses the existing season setting and a separate mod draw; it does not advance the world RNG responsible for the two remainder-velocity samples. It only sends the sound after an accepted block-entity compare, not on a rejected stale change.

The port already saves the latched recipe and timer. A new optional `scare` field saves the selected deadline with them, loads absent as false, and clears on conversion. This is intentional Rust clean-restart behavior, not a claim that the original Java tile saves its timer. The mode stays with its Capsid through withdrawal or lift; transfer does not copy it to the receiving cell.

## Reproduction

Use the mod-only standard `scripts/pack-mod.ps1 -Crate alexs-mobs` path and the tracked `scripts/scenario.ps1` with a fresh isolated run directory, a single sealed archive, compatible released Linux pack-dev and moddedmc-bot, `-Seed 23410 -SimulationDistance 4 -Compression -NoCache -Keep -FailFast`, and two private loopback ports. This run used the Git-backed runner with the project-only package built via offline Rust 1.100.0, in an isolated WSL2 checkout on Windows. Startup was Java-only with no login, Bedrock/NetherNet, updater, or shell telemetry. No host was compiled and no graphical client ran.

The three stock fixtures observe the actual committed path without overriding the calendar or random roll. Test-only red/green witness blocks record each Capsid's chosen path beneath the arena. A frozen publication barrier allows asynchronous world execution to publish an entity without advancing its exact age. Both paths still require their respective just-before, due, and post-due checks; the two stacked cases verify the original tagged remainder and its unchanged UUID after a clean restart. The private forced repetitions add `config-file ../fixtures/alexs-mobs-settings/force-seasons.json alexs-mobs/settings.json` before `start` and require each branch witness to turn green as it latches. The default runs leave this config unmodified.

Exact source and package SHA-256:

- Seasonal Rust: `f1ae6db4fbaee12a832b9d2ff9d88ba87947a84fac76d7795eab54cf4c63f821`; Git blob `05764e6fd4051efaafa960bcd601b291ddbb507c`.
- Standard archive: `7128a975642d996f434c7cc344396a196d87ed5bf93f28a5a592356e8a02c4f2`; native library: `b2912e78fef1b28f9ef876f71440605d5871ac9742e567bf6339ae5e31c3be4d`.
- Projected mod-only workspace lock: `9d206c2f4b8b954daa1c7c9a8970457cc333056c92a76251f928bf5434af7ea7`. All selected pins matched the tracked lock; no dependency version changed.
- First-party Linux release host `b44b8b55aeb14bdba4b1f1689ca9681ce610ffcd`, Pumpkin gitlink `2c3cf3e7c417c74d7dc4890f304fb7a3cf42ba38`; release archive `eb2f11e822ab8609ec491e9ab2405719e6cc0c413677e55475a53f39b3296316`. Pack-dev `6d3902b2b35c62649deec22a011cdf6af1dfd4a9f6660af833ee1a4d983fc627`; moddedmc-bot `7956383ed0f19e8c9ed94733f31cb0f927a977a80fc349e6f7959e924d5f500c`. Compatible released host, not a host built at this draft head.

## Native evidence

[Forced seasonal scenario](../../../tests/scenarios/w1-alexs-mobs-capsid-seasonal.txt): 41 checks, two clean boots and stops. Real Survival placement. Nothing at tick 1; two separate block sound packets at tick 2; no repeats after saving and restarting the two active timers. The 120-tick recipe retains input through 161, then converts on 162. The 200-tick recipe still converts on 202, and the diamond negative remains untouched without drops. Project scenario `eec57147493810e0295577a132d08390311d76832400cd9a9265dd0ebea24411`; native raw hash `716f1c40a9bb79ecafba3e9f3972e59cf286a97eccc1d816157c7eea514da1d3`; console hash `ec72aa332e43c33d30be177fbe7386927da49448c6f143c6822cfd2223d3d834`.

Mod-only Rust tests: 47/47. The focused tests cover first/second/third tick, forced short-circuit, explicit nonzero and zero draw, 120/200 deadline boundaries, absent field compatibility, round trip, and clearing after conversion. Log SHA-256 `b018b7906d5eaa912210ac10029c0b9db2b698ec965700c435e1d41f8c7f6ece`.

Branch-aware playback of the three stock fixtures: **385 checks across six runs with ten clean boots and stops**, all with the same sealed package. Each spawn/disc run independently matched the original item UUID at three points. Reload checks preserve a latched stock recipe, test the valid one-item override, reject the unsupported multi-unit winner without a conversion, and confirm fresh stock binding after removing the override. These are real tagged-input results, not a datapack or static parser pass.

| Case | Checks / boots | Fixture SHA-256 | Raw log SHA-256 |
|---|---:|---|---|
| stock-spawn-custody-default | 45 / 2 | `ecd876586e36117bcfe2461b772c041f98e66471d866f0acf6bd076693362391` | `1231c366495d4440d90a7bccfee0052ee184070704896bbc9a0ab66c8a55526c` |
| stock-spawn-custody-forced | 46 / 2 | `fc0ad6829b965ab1cef602546895c1674657f596e16ce9536d49db536f83943c` | `fff5f7541cee08e7d61064aaa8d6936d2beb4a204467986adb2331f470f52e93` |
| stock-disc-bridge-default | 73 / 2 | `061827f54e666a45dcb23d8585bee73e9b8604bf2904a5c1c2e4e5a0f98f202a` | `71d7f4977e2fe39fb790d7a18a7ed03821b16df47527caf75978654767419b9d` |
| stock-disc-bridge-forced | 76 / 2 | `997cc61d954dfa1bd375048f5ac5110206a05f9989e265a63475b14ef4c9326a` | `f887dc9043561555e4b2d262f3d57be4696c6345f04da7f1291a20f216a121a3` |
| reload-default | 71 / 1 | `92e1134db61a7d45316a827c8bfe89ae1c6900a8c09078c86eb569f50502b9c3` | `5bd51605c8ba68a7bfd0c99471e77d89fe4dc1db79f94a19dcfb4258f623f2eb` |
| reload-forced | 74 / 1 | `7e5615fa7a2472b2701294efefc547057086ef1d414cb6ef9a322f1db14986da` | `9532da8b2bc76832f8cf23ffb783d7aa591532b2aa5b4bfd04e2c5be641dfe5b` |

First failures kept separate: the original Git-less runner refused setup before server start (`66a87a10fb72a0dc66e568ecf1b1062522974e4b721ac7f3927650ac3f165e87`). Two branch-aware runner attempts could not address scoreboard holders on this host (raw `0c000fd4863c758fb0bc0338052cf3ee6ae66b81ab60c91596654abc844e85e4` and `f5b1c4fcd017d9ca3f640770ec0f58fa6186d50e615e94cafd6887958c904e74`). The first block-witness attempt sampled before the frozen publication drained (raw `51e06087081c0cd9cb7d746aac66e8489df784e5f3178c0d94ef81bed31ba22f`); a separate raw readback `bceaa449bec7e5667c66fd5341b2096b5a9373d3d38618af898ca01e309b5fd6` proved exactly one tagged Age 0 cod at block center with Y motion 0.2, both nonzero horizontal components in range, and all exact predicates after an idle frozen heartbeat.

## Still open

No claim about exact Java RNG sequence/probability measurement, acoustic or rendered-client quality, crash-time sound durability, arbitrary upper item handlers, Eye/rod atomic actor output, or full mod/active-pack parity. Pack asset placeholders remain in these runs. Previous crash-custody evidence is scoped to the original package and is not a new crash pass here.
