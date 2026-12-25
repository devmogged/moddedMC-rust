# Mantis shrimp moisture and carrier air

## Pinned behavior

[Alex's Mobs 1.22.9](https://modrinth.com/mod/alexs-mobs/version/1.22.9), commit `4733c6f994a3aaa266168045c3dba7d69018d471`, [EntityMantisShrimp.java:300–319](https://github.com/AlexModGuy/AlexsMobs/blob/4733c6f994a3aaa266168045c3dba7d69018d471/src/main/java/com/github/alexthe666/alexsmobs/entity/EntityMantisShrimp.java#L300-L319), blob `dd60b6b88538c523e5997a7889a94277bb59a17e`.

The release keeps a separate 60,000-tick moisture clock. Active dry shrimp spend one unit per tick; hydration resets it. Dehydration resets the command and can cause damage only at the separate expiry and retry cadence. With NoAI, it replenishes air without advancing normal moisture logic. Levitation and other tick paths are independent.

On the pinned Rust host, the [axolotl carrier's native base tick](https://github.com/devmogged/mmc-engine/blob/2c3cf3e7c417c74d7dc4890f304fb7a3cf42ba38/crates/pumpkin-core/src/entity/passive/axolotl.rs#L474-L485) also decrements the [carrier's separate air counter](https://github.com/devmogged/mmc-engine/blob/2c3cf3e7c417c74d7dc4890f304fb7a3cf42ba38/crates/pumpkin-core/src/entity/passive/water_animal.rs#L38-L59) and can apply its own dry-out. The existing SDK air setter holds a safe carrier air reserve for this species, and the native NoAI reader controls only the species moisture branch. The existing authored moisture expiry and dry-out damage call remain active when AI is enabled. This is not a blanket cancellation of incoming damage, an engine change, or any claim that carrier Air NBT implements every Java rule.

## Reproduced difference

On exact `98eeca25` candidate `6dbd89a11e9f5a78a93bdace80ea920bc841921c9b0bf84f429839a2e991298e`, two normal-health shrimp started in a dry enclosure with carrier Air set to 1 to cross the otherwise long native timer boundary. After 22 actual world ticks:

| Specimen | Active health | Carrier air | Species moisture |
|---|---:|---:|---:|
| AI enabled | 18.56 (started at 20) | -1 | 59,978 |
| NoAI | 20 | 89 | 59,978 (expected 60,000) |

The active case lost health even though its authored moisture was far from expiry. The observed NoAI moisture then failed the release assertion. Baseline fixture SHA-256 `3614a0fd68f7278e162b3f90450b582efc9dd30d0ed1c0aad431c8999d9c5bf4`; raw `04641eb03b49a8d1915a67ca9e7c48c39ab85d0598e83e1224eea76f4dd3a728`; one clean stop. Earlier setup attempt matched the wrong native selector response and stopped before advancing the animals (raw `d54a386f3feaaba9e99cfa187f52077952502a664685d4720862973595d1d172`); it is not counted as a behavioral failure.

The fixed package completed **23 checks in one clean boot**. Both shrimp stayed at 20 health and read 300 carrier air. After 22 dry ticks, the active specimen was still governed by 59,978 species moisture and the NoAI specimen retained 60,000. Re-enabling that same specimen yielded 59,995 after five ticks. Putting the active specimen into real water restored its separate counter from 59,973 to 60,000. Both still had full health. The process and both loopback ports closed normally. This is a short native boundary proof, not a full-session depletion, graphics, or restart claim.

Package SHA-256 `74d6bfb36c6b8531ec2c789b2978e67f0f818e8b7b02aa2b7261407ccf398f04`; embedded Linux library `70ce03a63861a370c3aa0c5a0564d410319981e9de32c9a42c9914e04d46f621`. Native raw log `dafb9b1c1c75671256ad5d0ac731514eb9d4c0f844060d0bc799df2b38e6695d`; console `4a7c41180386280cd82e22934c783639db5ba0f5bf0c68b6bd562697f98f8243`. Format passed and **51/51** Rust tests passed, including the NoAI boundary, authored dry-out cooldown and ordinary hydration unit. Unit log `f9f93e1c47192a3eba709ce798da20b590ae184f88560ce92309142f446beffc`; pack log `0827e81fc45011378564141a3df12872064a850cfc1359c70a9f0023d7af9a79`.

## Reproduce

[Pinned scenario](../../../tests/scenarios/w1-alexs-mobs-mantis-shrimp-moisture.txt), SHA-256 `e2d3936acd2ddc9373894447d8afde6a3655b1d9d56c36684b77cdbe7378d910`. Use a single standard package from `scripts/pack-mod.ps1 -Crate alexs-mobs`, exact verified match to this crate's source, fresh isolated Java-only loopback world, `-Seed 23410 -SimulationDistance 4 -Compression -NoCache -Keep -FailFast`, and the released matching pack-dev and bot. No shaking, Capsid, art, or graphics were rerun for this check.

- Formatted `mantis_shrimp.rs` SHA-256 `f42e2bebce3eb603849f56666827cdf1ab53891544fcadd8e44139bc22e8af19`. Rust 1.100.0, `cargo test --locked --offline -j 1 -p alexs-mobs`; projected lock `9d206c2f4b8b954daa1c7c9a8970457cc333056c92a76251f928bf5434af7ea7`, selected pins match the tracked lock.
- Approved released Linux pair `b44b8b55aeb14bdba4b1f1689ca9681ce610ffcd`, engine `2c3cf3e7c417c74d7dc4890f304fb7a3cf42ba38`. Pack-dev `6d3902b2b35c62649deec22a011cdf6af1dfd4a9f6660af833ee1a4d983fc627`; moddedmc-bot `7956383ed0f19e8c9ed94733f31cb0f927a977a80fc349e6f7959e924d5f500c`. Compatible released pair, not host binaries built at the draft head.

## Separate remaining blocker: Lobster land impulse

[Release lobster](https://github.com/AlexModGuy/AlexsMobs/blob/4733c6f994a3aaa266168045c3dba7d69018d471/src/main/java/com/github/alexthe666/alexsmobs/entity/EntityLobster.java#L100-L129) extends WaterAnimal and delegates ordinary dry travel. Its pinned [cod carrier](https://github.com/devmogged/mmc-engine/blob/2c3cf3e7c417c74d7dc4890f304fb7a3cf42ba38/crates/pumpkin-core/src/entity/passive/abstract_fish.rs#L125-L143) adds a separate randomized impulse, clears on-ground state and makes the flop sound in [the pre-AI step, before the NoAI/selector check](https://github.com/devmogged/mmc-engine/blob/2c3cf3e7c417c74d7dc4890f304fb7a3cf42ba38/crates/pumpkin-core/src/entity/living.rs#L2521-L2554). Existing land steering and floor-contact repair do not own that impulse. The proposed [engine change](https://github.com/devmogged/mmc-engine/pull/601) turns off just that impulse and its matching sound for an individual fish. The host applies the setting to registered Lobsters at creation or load; it does not erase unrelated velocity. On older hosts the mod still loads but the cod hop remains.

The stock-host comparison uses a dry glass floor, normal gravity, a stationary observer and an unmounted fish with ordinary AI. In a 90-tick sample, the old Lobster spent 75 ticks above the floor, and the client heard a cod flop. The new test requires the same Lobster to stay grounded before and after a real save/restart. A second test uses Survival to capture a rare live Lobster, restarts with the filled bucket, releases the same variant and measures it on the same dry surface. Ordinary cod and the unrelated Devil’s Hole Pupfish must still hop and make their sound. These checks test the carrier behavior, not full original movement or visuals.
