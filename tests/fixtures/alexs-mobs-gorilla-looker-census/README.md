# Alex's Mobs Gorilla looker census readiness

This fixture exercises the existing Gorilla looker on main. [PR #5862](https://github.com/devmogged/moddedMC-rust/pull/5862) replaced the old capped entity census with the world's players plus a strict three-axis body intersection test. The SDK resizes the player list until it fits. Do not restore the older broad living-entity scan from #5643: it would undo that optimization.

The three scenes are not live evidence yet. They observe only candidate selection and saved selection across a clean restart, not pursuit, chest animation, graphical appearance or overall mod parity. Keep the legacy control and the new implementation on separate matched builds.

Three independent fresh private worlds use the same matched package:
a baseline with no ordinary crowd, 257 live NoAI chickens in the
crowded arm, and a no-eligible control with no crowd. The old
`q-sd-stegonaut-aura-crowd.txt` scene (4fa2a872) demonstrates the exact
eight doubling console commands for 256 distinct actors plus one.
Here the separated grid stands behind the Gorilla, wholly within its
own body inflated by 20. The current engine's chicken has max health
4, narrow adult body, and is living. Both pre/post guards count all 257
tagged chickens, all 257 healthy NoAI in the strict inner volume, and
258 total ordinary actors including the Gorilla; each other arm
requires no crowd and exactly one ordinary actor. Both pre/post arms also
require exactly four connected players, excluding any unplanned candidate. The legacy host query visited ordinary entities before players. Its 256-entity cap could therefore omit every player in the crowded arm. The player-only implementation on main does not enumerate the chickens.

The isolated loaded arena is dry and clear. Natural spawns are disabled.
A fresh precondition refuses any unrelated ordinary actor in the entire
relevant cell volume rather than deleting it. Four actual connected
bots use the current `botstart`/`botselect` grammar (see 3186a655);
each is manual physics and has an explicit mode and cardinal pose.
The Gorilla's foot position is (1028.5, 105, 1028.5). An eligible
south player is eight blocks away (yaw 180); another eligible east
player is twelve away (yaw 90). A nearer spectator north is looking
toward the actor but excluded; a closer west survival player looks
away. In the negative arm both otherwise-eligible players also look
away. All four are in the body-20 envelope. Actual raw position,
rotation, mode and UUID snapshots for the four players are required
before and after the scan. The current source dot/nearest predicates
are evaluated on the verified geometry; thirty cardinal eye-level
cells are independently checked air. The current raycast host returns
a block only on actual collider hit. This is a tightly authored
fixture precondition, not a general visibility or first-tick claim.

Freeze before spawning the tested actor. The existing native
`alexsmobs gorilla` command, old w1 damage scene (11a118eb) and exact
saved variant format establish the adult wild silverback with NoAI
temporarily true. Require two actual *completed* simulation ticks for
the existing lifecycle geometry, not elapsed wall clock; read age,
NoAI, exact variant, position and geometry-mode byte. Require absent
looker's delay and starer before enabling the native AI, then re-read
the actor position and geometry. No observed selection or delay is
seeded. Dry/no damage/no owner/no other similar actor/cub/food or
fox inputs are deliberate: the pinned polar bear native goals and
higher mod goal predicates don't receive those known candidates.
The pinned full selector alternates with running-only selector
passes. The next two completed ticks expose actual scan receipt
without simply assuming it ran: the source CAN_START writes its
initial positive 100..299 little-endian delay **before** any candidate
query. A missing/wrong delay, unexpected state, crowd, pose,
geometry, clock or identity makes the fixture invalid. It is **not**
a product selection failure. No claim that a goal started movement
is inferred from the delay or receipt.

While frozen, two complementary read-only presence probes record
exactly one of STARER present/absent; when present, query the raw
saved ByteArray. The current host opaque key is persisted directly
under the entity's data compound (efd62a6c). The native UUID is its
16 actual bytes; the current NBT UUID IntArray is four signed
big-endian 32-bit chunks (engine tag.rs 7d6aaf01). The candidate
expectation is the actual nearer eligible UUID in both baseline and
crowded cases, no selection in the negative case. The same raw scene
can also diagnose the legacy crowded absence without a fabricated
query failure, but only as a separately matched old build. A valid
scan with a different/absent selection is reported distinctly from
fixture invalidity. A checker cannot establish continuous player
pose or actual motion/effect/animation; these remain outside this
isolated receipt.

After witnessed scan, save and stop normally without further ticks.
The current scenario runner's `start frozen` sets the pack-dev
freeze option before its first simulation tick (ab983d2a; dev
main.rs 7d25d6b7). Join the same near account, read the same actor UUID,
near UUID, raw delay and geometry, and observe persisted STARER or
absence with the same complementary probes. Equal completed-clock
receipts bracket the cold read. This observes saved raw state only,
not new cold selection, natural navigation, animation, or AI cadence.

## Future verification (authorized isolated matched runtime only)

For the historical A/B, use the complete trees of #5862 (`430e91d892f548d18e737b82260b8a3e0ecded08`) and its first parent (`93e3f895201d19f186261c76bde0bc4efc844a3d`). Each arm needs its own matched pack-dev host, bot, Alex's Mobs package and pinned engine. To qualify a later main, record its exact SHA and gitlink and run fresh; the old receipt cannot stand in for that result. Do not substitute a previously cached
older preview, fetch external media, change normal profile/launcher,
or expose public tunnels. Use three *distinct fresh* owned directories
per build and actually free game/pack port pairs. If the clean arena
or any validity guard fails, retain the failed logs; do not treat it
as an old/candidate selection result. With the matched artifacts
already available, from the repository root:

```powershell
./scripts/scenario.ps1 -Scenario tests/scenarios/alexs-mobs-gorilla-looker-baseline.txt -RunDir run/gorilla-candidate-baseline -Fresh -Keep -FailFast -NoCache -PackagedAssetsOnly -RequiredMmcCount 1 -Port 25565 -Seed 12345
./scripts/scenario.ps1 -Scenario tests/scenarios/alexs-mobs-gorilla-looker-crowd.txt -RunDir run/gorilla-candidate-crowd -Fresh -Keep -FailFast -NoCache -PackagedAssetsOnly -RequiredMmcCount 1 -Port 25568 -Seed 12345
./scripts/scenario.ps1 -Scenario tests/scenarios/alexs-mobs-gorilla-looker-negative.txt -RunDir run/gorilla-candidate-negative -Fresh -Keep -FailFast -NoCache -PackagedAssetsOnly -RequiredMmcCount 1 -Port 25571 -Seed 12345
python tests/fixtures/alexs-mobs-gorilla-looker-census/verify.py run/gorilla-candidate-baseline run/gorilla-candidate-crowd run/gorilla-candidate-negative
```

Repeat the same three scenes against a separate exact matched old
parent and three other fresh directories, then invoke the verifier
on those old directories with `--legacy-crowd`. That validates the
specific expected old crowded absence only if all *actual* scan and
eligibility guards succeeded and both other controls behave as
expected. It does not assert that any old run has already occurred.
The two build groups have separate exact host/bot/package provenance;
each group requires one common package digest, actual independent
scenario PASS results and normal process exits, full logs and
retained isolated worlds. The sample ports are not reservations.

Synthetic tests use invented logs and inspect the authored scene
only. No actual native census, original runtime, owner/selection
behavior, cold selection, movement or broader Alex's Mobs acceptance
is established by adding these files. Actual old/new trial results remain outstanding.
