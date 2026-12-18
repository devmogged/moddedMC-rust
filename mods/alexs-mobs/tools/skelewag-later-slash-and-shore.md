# Skelewag: later slash pulses and dry rider threshold

Continues [the first-keyframe receipt](skelewag-underwater-keyframes.md). Pinned Alex's Mobs 1.22.9 [`EntitySkelewag.java`](https://github.com/AlexModGuy/AlexsMobs/blob/4733c6f994a3aaa266168045c3dba7d69018d471/src/main/java/com/github/alexthe666/alexsmobs/entity/EntitySkelewag.java#L122-L161) increases land progress only on dry ground, reduces it otherwise, ejects passengers at 5, and hits at slash ticks 5, 10, 15 and 20, not 25. This receipt covers later hit eligibility and the dry threshold, not a free-running encounter.

## Later slash pulses

The combined native trial passed all **23 checks in the slash phase** before a separate shore setup stopped it. Four isolated submerged lanes used actual pig-sourced revenge damage; each target was untouched by an earlier hit, so invulnerability from preceding pulses cannot hide a qualifying hit. The author only seeds the clip/clock input.

| Live clock before processing | Before the next tick | After processing |
| --- | --- | --- |
| Slash 10 | 10 health | 8.5 health |
| Slash 15 | 10 health | 8.5 health |
| Slash 20 | 10 health | 8.5 health |
| Slash 24 | 10 health | 10 health, clock reset to None/0 |
| Following terminal control tick | 10 health | 10 health |

The standalone `tests/scenarios/w1-alexs-mobs-skelewag-later-slash.txt` is the unchanged exercised prefix plus the ordinary shutdown guards; the extracted file was not launched again. The combined trial exited 1 only after failing the subsequent real-floor contact preparation, before mounting its shore riders or testing ejection. It stopped cleanly. Combined fixture SHA-256 `8585624f35a8190c6cdd739735645e29d22328d34defae35f3ce59415bc5d938`, raw `073a4822207980c7902b52afa6a333d5d1f3328128906f62358ef6217a5b491e`, console `2b9473e7ca985302ae56a74ce604ad3bc0b6297376eb999686f2e1aef4163ef0`. Extracted scenario SHA-256 `83ddb53ef0009b44e22b5ef329f1d9f76be8b61ab9de41f6b722377b062dace1`. This does not prove four damage applications against a single victim through native hurt immunity or natural charge selection.

## Dry rider threshold

The isolated fixture checks a real dry floor, a submerged floor, and an airborne location, but deliberately supplies the ground flag and starts progress at 4. All three tagged passengers were confirmed mounted before the native tick.

- **Dry grounded:** ground flag still 1, progress **4 → 5**. The original rider still had 10 health. The one-shot native riding query reported `Pig is not riding any vehicle`. In the pinned [`ride.rs`](https://github.com/devmogged/mmc-engine/blob/2c3cf3e7c417c74d7dc4890f304fb7a3cf42ba38/crates/pumpkin-core/src/command/commands/ride.rs#L82-L107), the no-vehicle result returns before modifying either entity, so this confirms a release by the preceding tick, not by our query.
- **Wet grounded:** ground flag still 1 and progress **4 → 3**.
- **Airborne:** ground flag still 0 and progress **4 → 3**.

The intermediate shore attempt stopped before the test tick because a scoreboard observer did not increment, even after direct mount controls succeeded; raw `74be66e9aa082edd21d7509c8c2da0dade9d2993c1d5b734ff992008c57f4b2a`. The source-directed one-shot query replaced that observer. The final run passed 25 observations and recorded the dry rider outcome, but the log matcher expected “not riding anything” and did not accept “not riding any vehicle.” It exited 1 and stopped cleanly **before** the wet and airborne post-tick passenger checks. Those passenger outcomes and an unscripted landing are still unproved. The checked-in `tests/scenarios/w1-alexs-mobs-skelewag-shore-rider.txt` changes only that matcher; it has not been rerun. Final tested fixture SHA-256 `5b608604512abe5164aa1b641818f7a2a2086798affec3e2d68c2046d6700d13`; checked-in variant SHA-256 `5d005a746fa7c1a79052c3bfc9c61ef9de3a785fcb7a87cf0bff27cb5348d524`; final raw `1c1684ffe18bc3512e63fc318fb5470f8262994d5472ca2c49ff9a1a74bbfea9`, console `6a98d0dc0705f47cc490326f115440fac1894145c623108bbca89022479597fc`. No earlier failure is erased.

## Provenance and remaining scope

The same sealed `92092ed8` runtime archive `74d6bfb36c6b8531ec2c789b2978e67f0f818e8b7b02aa2b7261407ccf398f04` on the verified first-party released Linux pair `b44b8b55aeb14bdba4b1f1689ca9681ce610ffcd`, with engine `2c3cf3e7c417c74d7dc4890f304fb7a3cf42ba38`, was used for all receipts. Compatible released host, not a host built from the draft. Exact binary hashes and guarded replay settings are in the earlier receipt (seed 23410, simulation distance 4, Java-only loopback; no telemetry, update check, Bedrock or NetherNet). No new package, runtime changes or original assets. No natural pursuit, independent line-of-sight rejection, knockback vector, genuine dry landing route, client or pack completion claim.
