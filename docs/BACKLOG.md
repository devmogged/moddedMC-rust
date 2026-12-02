# Backlog

Single queue and progress tracker. Evidence snapshot: 2026-12-02, main at
`4d754ddf` (2,279 reachable commits; 375 merged PR records retrieved from GitHub), with the concurrent Lootr #580 evidence incorporated on rebase.
The snapshot is not a claim that all merged features pass release parity.
See [BUJA.md](BUJA.md) for source/version/license pins, [ROADMAP.md](ROADMAP.md)
for direction, [CLIENT-CHECKS.md](CLIENT-CHECKS.md) for owner checks and
[work-loop](../.agents/skills/work-loop/SKILL.md) for claims. GitHub issue comments,
assignment and active branches supersede this dated table. Status means:
`done` = scoped acceptance recorded, `doing (who, #issue)` = active or held scope,
`todo` = not started or incomplete without a confirmed worker. A merged slice,
source code, unit tests, bot runtime, crash testing and real-client verification
are different evidence levels. No percentage extrapolation from commit count.


## Foundations

| ID / scope | Status | Result / remaining work |
| --- | --- | --- |
| F1 Engine fork / profiles | done | Pumpkin fork and separate engine workspace; pack profile and drop-in integration, see STATUS.md. |
| F2 Differential harness | done | Windows/Linux pack comparison (fc14f9eb), biome quart diffs (310a81c9), acknowledgement fix 2f07baa9 and harness docs #217; new parity cases still needed per system. |
| F3 Pack builder | todo | Local and prebuilt .mmc, cache and manifests; #209/#212 fix target libraries/resolution. Index/git sourcing and actual Pi deployment acceptance not established. |
| F4 Content model and ABI | doing (W2/W7, host requests below) | Registered native content, persistent IDs, assets/datapacks, versioned interfaces; #72/#113 widened runtime IDs; Generic food, block-item defaults and stuck movement #266 validated; remaining generic interfaces and client carriers tracked below. |
| F5 Pi benchmark | todo | No current 10-player Pi 5 p50/p95/p99 MSPT, RSS, disk and bandwidth run; after correctness. |
| F6 Drop-in mods | done | Chunky 1.5.66 checkpoint/dimension scenario #163; 4,225/4,225 chunks and restart/cancel. Historical drop-in radius 1000: 26.30s/587 MiB vs compiled-in 28.55s/602 MiB (STATUS.md). |

## Engine parity (E1-E11)

| ID / scope | Status | Result / remaining work |
| --- | --- | --- |
| E1 Audit | done | parity.md breadth audit; remaining differential fidelity belongs to individual systems. |
| E2 Datapack worldgen | todo | E2 implemented in slices; E2-PLAN.md: Nullscape 12/12 locate queries, Nether 3/3 ruined portal starts; #3-#8, matched-order pack decoration and full-height parity remain. |
| E3 Architecture determinism | todo | No proven x86_64/aarch64 byte-identical chunks. |
| E4 Lighting | todo | Native light registration requests #279 and runtime fixtures are not complete vanilla propagation parity. |
| E5 Mob AI, spawning, loot | todo | Native mob goals and pack spawns/loot landed (b6ae104c, e89aa363, #522); vanilla AI/brains, spawning and loot need differential validation using Pumpkin planned AI design. |
| E6 Villagers/trading/raids | todo | Native merchant interface 8b22b026; Easy Villagers uses real offers; vanilla POI/brains/trades/raids incomplete; #303. |
| E7 Redstone | todo | Create redstone mode, moving links and vanilla interaction tests exist; vanilla update-order differential parity remains. |
| E8 Nether/End/portals/dragon | todo | #269 Nether hash order fixed; E2-PLAN.md documents fortress/portal/End fixture gaps; full vanilla dimension progression and dragon fight unverified. |
| E9 Enchanting/brewing/anvils/smithing | todo | Native portable anvil (4507d002), real recipe choice and machine integration; vanilla GUI and exact costs/remainders need comprehensive parity. |
| E10 Advancements/stats/commands | doing (W6, #543) | Native recipe acquisition (#544/#552); #543 dynamic item-tag predicate, #399 command tags, #43 permission/command words remain. |
| E11 Generation speed | todo | Historical 2,601 chunks: 44.3s single thread, 4.9s on 16; optimize only after correctness, remeasure on Pi. |

## World and storage

| ID / scope | Status | Result / remaining work |
| --- | --- | --- |
| W1 Format comparison | todo | Historical 16,129 chunks: pump 376 MB vs vanilla Anvil 197 MB; need size/write/load measurements. |
| W2 Compact format | todo | Palette packing, trained zstd dictionary and per-chunk hash not accepted. |
| W3 Deduplicated snapshots | todo | Agent FastCDC file chunks, backup/restore/GC and transactional fixes #213, 490bab96; real-world dedup and chunk-level format still unverified. |
| W4 Anvil round trip | todo | Lossless modded export/import and cross-format fixture not established. |
| W5 Chunky | done | W9 #160 closed, #163: 9 tests, 50/4,225 checkpoint, 4,225/4,225 finish, dimension and cancellation. Alternate patterns/rate controls and region cache limitations documented; Pi bench after ports. |
| W6 Untouched chunk elision | todo | Wait for E3 deterministic chunk proof. |

## Companion and network

| ID / scope | Status | Result / remaining work |
| --- | --- | --- |
| C1 Handshake / distribution | todo | Protocol 1 + mandatory companion e1beea72, Fabric build #60/#62 (13 tests), packaged release 8c0a078b; full official-client compatibility still needs owner checks. |
| C2 Content-hash assets | todo | Verified manifest/cache and download; #551 exact New Age/Create asset pack; cache bound a893ed01; real-client reload/pack integration acceptance remains. |
| C3 Chunk cache | todo | No complete negotiated hash cache for chunk data; after correctness. |
| C4 Compression | todo | No verified negotiated packet zstd/dictionary; app runtime zstd patches are separate. |
| C5 Data-driven renderers | doing (sting-raider, #199) | Native mob model/keyframe delivery e89aa363/f891f3d3, worn rigs and dragon visuals; Create/other port geometry, moving structures, animation and stock-client acceptance remain. |
| C6 GUIs, HUD, controls | todo | Pack screens, actions and keybindings (#48, 1b48b007), item command tooltip #265, wide count sync 9c86bd50, native menus; general value boxes, goggles #563 and port UI/particles remain. |
| C7 Send scheduling | todo | Nearest chunks, rate shaping and view updates need measured uplink parity; optimize after ports. |

## App, agent, join

| ID / scope | Status | Result / remaining work |
| --- | --- | --- |
| A1 Device agent | todo | Install/deploy/start/stop, stats, console, FastCDC backups, pregen and safe updates (#200/#210/#213); real Pi installation and full telemetry acceptance remain. |
| A2 Desktop app | todo | Tauri device/server/pack/mod/backup/pregen UI, setup and known uploads #220; real multi-device and update test remains. |
| A3 Join | todo | Official launcher/Prism/MultiMC profile installation, headless mocks, packaged companion release 8c0a078b; official launcher real play/reload remaining. |
| A4 Brand | todo | Pumpkin-based Modded icon in app; final name/branding owner decision, no confirmed final acceptance. |


## Ports

One row per `port` in [BUJA.md](BUJA.md) (33). Owners below are the requested
W1-W9 / sting-raider / Sol roster, based on explicit issue claims and worktree
evidence; where a separate named account or non-roster worker holds a job, the
roster owner is `unclaimed` **only within this roster**, not permission to take
the already-assigned issue. Confirm on GitHub before taking anything. Sol owns
Create core in the main checkout; other workers stay in their own worktrees.
The BUJA version table is historical; where a newer exact release is pinned in
the issue, that pin governs.

| Mod | Roster owner | Status / issue | Result / what remains |
| --- | --- | --- | --- |
| Alex's Caves | unclaimed | todo | No main crate; private snapshot draft only, survey 2.0.2 and worldgen/mob/boss APIs. |
| Alex's Mobs | sting-raider | doing (sting-raider, #207) | Crow, raccoon, mimic octopus merged (4d0b5bc0/f1927f79/794f5c22); remaining species, AI, models and client parity. |
| Chunky | W9 | done (#160) | 1.5.66 #163 merged, 9 tests and 4,225 chunks with restart; see W5 above for limitations. |
| Corpse | unclaimed (held by KaustuvMohapatra) | doing (KaustuvMohapatra, #31) | Durable death inventory and personal history #257; owner recovery was exercised; remaining source/restart/client acceptance tracked in #31. |
| Create More Recipes | W3 | doing (W3, #69) | Snowman cooler, block spout and smithing press landed, #208 retry; remaining fan/processing integration and all 9 recipes against release. |
| Create | Sol; W4 #70; W5 #71 | doing (Sol/W4/W5, #30/#70/#71) | Kinetics, contraptions, belts, boilers, trains and mail (#472), packages/chain spans #555, displays/controls #520; trains, palette/doors #13-#42/#58/#64/#66 and client checks remain. |
| Create: New Age | W2 (handed to owner) | doing (owner client check, #68) | 36 blocks, 18 items, 652 states, 55 recipes; #558/#569/#571/#573 passed; #543/#394/#563/#568/#576-#578 and real client remain. W2 free for host. |
| Create: Central Kitchen | unclaimed | todo | Unpacking planner and exact stack identity #225 merged; full Farmer's Delight/arm/deployer/transport hooks not accepted; no dedicated issue found. |
| Create: Copper and Zinc | unclaimed | todo | No main crate or dedicated issue found; pin 2.0.0, review license and recipes. |
| Create: Enchantment Industry | W3 | doing (W3, #69) | 2.5.4 grindstone, XP fluids/hatch/basin and lantern #561; printer/Blaze Enchanter/hyper-enchanting, recipes and client remain. |
| Create Recycle Everything | unclaimed | todo | No main crate or dedicated issue found; 1.0.2 recycling and three item types. |
| Create: Ultimate Factory | unclaimed | todo | No main crate or dedicated issue found; 2.2.4 recipe/automation compatibility. |
| Create Crafts & Additions | W1 | doing (W1, #67) | Motor/alternator, wire/storage, servo, Tesla, liquid burner #575; native fluids #406, mod-side food/defaults/stuck integration (host #266 ready), advancements #543 and client parity remain. |
| Easy Villagers | sting-raider | doing (sting-raider, #195) | Native merchant and editable inventory viewer, machine config and harvest data d124e07b; full workstation/trading/reputation/client acceptance. |
| Epic Knights | sting-raider | doing (sting-raider, #193) | Equipment and component-preserving dye recipes 2a28e3f1; remaining combat, shields, armor visuals and exact release checks. |
| Explorer's Compass | W8 | doing (W8, #34) | Paid search, target and restart #433; #43/#432 safe teleport/catalog and graphical wear. |
| Farmer's Delight | unclaimed (held by KaustuvMohapatra) | doing (KaustuvMohapatra, #18) | Crops/storage, rope, food, 74 source profiles, pie crust #475; cooking/remaining recipes and client parity. |
| L_Ender's Cataclysm | unclaimed | todo | Private Cataclysm branches exist (not accepted main port); confirm owner before claim, 3.33 bosses/structures/equipment. |
| Legendary Monsters | W9 | doing (W9, #35) | Native encounter snapshot #441, 6 slabs/36 states #525, 6 stairs+6 walls/2,424 states #545; custom blocks/combat and client checks. |
| Lootr | W9 | doing (W9, #36) | Exact preimages #482, #512 four forced-crash boundaries and two-player fence, world-drop #522; #580 conversion restrictions and durable slot/cursor throws pass (7 diamonds + 3 gold ingots recovered); #583 conversion disable, #587 administrative selector clear, and configurable comparator strength across all seven registered variants tested across restart; remaining release/client checks. |
| Musket Mod | sting-raider | doing (sting-raider, #191) | Native port on main; #249 Quick Charge over-level timing, projectile/reload and client acceptance. |
| Nature's Compass | W8 | doing (W8, #34) | Paid biome search and persistent wear #433; #43/#432 and graphical checks. |
| Polymorph | unclaimed (held in separate 63-polymorph worktree) | doing (Noel-Alex, #63) | Real player/Crafter recipe selection 83d1ade7/0c6c1caa; furnace/smithing/persistent player IDs and graphical recipe widgets. |
| Quark | W6 (25660 worktree; roster inferred) | doing (Noel-Alex, #270) | 4.1-489 pinned in issue; compressed/wood/stone palette, paper walls #459; 163 source modules, 144,098 measured release states; #279/#293/#408/#400 and remaining mechanics. |
| Recruits | sting-raider | doing (sting-raider, #205) | Native recruitment, equipment and combat code on main; full orders, AI, config and release/client acceptance. |
| Refined Storage | W8 | doing (W8, #46) | 3.2.1 grids/autocrafting, controller #556, security #559, mixed fluid disks #562 (87 tests); network bridge, automation, Constructor #542 and #540/#541. |
| Siege Weapons | sting-raider | doing (sting-raider, #202) | Native projectiles/ignition 39ca697b and release sound/inventory; complete equipment/impact/restart/client verification. |
| Simple Storage Network | unclaimed (held by Noel-Alex, worker-23) | doing (Noel-Alex, #47) | Separate origin/ws/simple-storage-network; ghost-grid Crafter feeder draft, not main accepted; topology, transaction, terminal and runtime checks. |
| Small Ships | sting-raider | doing (sting-raider, #198) | Native helm/zoom af9195da, pack assets; complete sailing, collision/passenger/cargo and client verification. |
| Sophisticated Backpacks | sting-raider | doing (sting-raider, #204) | Linked storage, six portable cooking variants, anvil, void/compacting/infinity, loot and dye; d56f096a remaining portable/upgrade and client parity. |
| Sophisticated Storage | unclaimed | todo | No main crate or dedicated issue found; snapshot notes only; share generic inventory capabilities, not Backpack-specific behavior. |
| Steam 'n' Rails | unclaimed | todo | Wait for Create train acceptance; pin 1.7.3 and port tracks/rolling stock/schedules. |
| Waystones | unclaimed (held by KaustuvMohapatra) | doing (KaustuvMohapatra, #16) | Wayshrine demo is not Waystones; no main waystones crate; honor existing claim, full variants/teleport/costs/menus remain. |


Saints Dragons is an additional owned port outside the 33 inventory rows:
sting-raider, doing (#188-#201, #145, #246/#247). Native species, riders,
combat, rigs and pack screens are merged; movement, perception, breath,
projectile, ability, family/config and visual parity remain. Do not take it
from its current owner.

Historical queue completions: #60/#62 companion build, #50/#226 container
transfer, #51/#227 XP debit, #151 pre-block-use, #306/#326 player transactions,
#139 thermal/nuclear hooks, #72/#113 wide runtime state registry, #160/#163
Chunky. The old noncreate snapshot remains in private devmogged/mods-private
(`wip/noncreate-20261128`, corresponding engine `wip/noncreate-engine-20261128`):
take only owned, reviewed slices; never merge wholesale. Preserve benchmark
evidence in [historical Create scale benchmarks](ws/create-scale-benchmarks.md).
Wayshrine demo, native counter and TeaVM experiment were foundational proofs,
not additional accepted BUJA ports.

## Next

Free workers take the first unclaimed, dependency-ready job below from top to
bottom. Claim each GitHub issue individually (comment with worker label, branch
and scope, assign to the account, recheck for earlier claims). Existing active
claims win; an open owner-client-check handoff is not an active worker assignment.
Do not take sting-raider's issue or branch. Reuse the same worktree and target.
Do not start another port while holding an unfinished implementation job.

1. **Host API requests blocking ports - W7 and W2.** Take separate issues,
   ascending issue number within the open request list below; skip assigned or
   actively claimed issues, check for superseded implementations and duplicates
   before coding. Generic, append-only contracts only; all mod policy stays in
   mod crates. #543 stays with W6 (engine), #563 with Create providers, #309 with
   Create; they are not competing host claims. Confirm current GitHub state,
   not just this snapshot.
   - [#43](https://github.com/devmogged/moddedMC-rust/issues/43) Expose native command words and player permission levels - held by KaustuvMohapatra, skip unless released
   - [#248](https://github.com/devmogged/moddedMC-rust/issues/248) fix(host): validate simple particle types and packet spread - held by sting-raider, skip unless released
   - [#273](https://github.com/devmogged/moddedMC-rust/issues/273) Expose exact-preimage player inventory slot mutation for native mods
   - [#279](https://github.com/devmogged/moddedMC-rust/issues/279) Expose native block light, fire, fuel and compost registration
   - [#293](https://github.com/devmogged/moddedMC-rust/issues/293) Expose native vertical slab placement and replacement behavior
   - [#302](https://github.com/devmogged/moddedMC-rust/issues/302) Expose native biome-scoped world generation feature registration
   - [#303](https://github.com/devmogged/moddedMC-rust/issues/303) Expose additive native trades on vanilla villager professions
   - [#304](https://github.com/devmogged/moddedMC-rust/issues/304) Expose position-dependent native block and item tint rendering
   - [#317](https://github.com/devmogged/moddedMC-rust/issues/317) Prevent native blocks from inheriting incorrect carrier mining tags
   - [#332](https://github.com/devmogged/moddedMC-rust/issues/332) Expose cancellable player block-attack start for native items
   - [#338](https://github.com/devmogged/moddedMC-rust/issues/338) Scale native ladder carriers for combined Quark and Create content
   - [#347](https://github.com/devmogged/moddedMC-rust/issues/347) Opt native blocks into sneak-use with occupied hands
   - [#349](https://github.com/devmogged/moddedMC-rust/issues/349) Expose dynamic native comparator output from world state
   - [#351](https://github.com/devmogged/moddedMC-rust/issues/351) Fix immovable piston reaction mapping in generated native block states
   - [#362](https://github.com/devmogged/moddedMC-rust/issues/362) Fix managed inventory view detection and reentrant player transaction sync
   - [#376](https://github.com/devmogged/moddedMC-rust/issues/376) Support native datapack filtering of vanilla recipe IDs
   - [#385](https://github.com/devmogged/moddedMC-rust/issues/385) fix(host): include language assets for custom sound subtitles
   - [#388](https://github.com/devmogged/moddedMC-rust/issues/388) Expose independent native block-state physics predicates
   - [#389](https://github.com/devmogged/moddedMC-rust/issues/389) Expose native placement survival and synchronous neighbor-shape callbacks
   - [#394](https://github.com/devmogged/moddedMC-rust/issues/394) feat(host): private transient wire preview with exact player outline hit
   - [#396](https://github.com/devmogged/moddedMC-rust/issues/396) Expose native landing damage multiplier for custom blocks
   - [#397](https://github.com/devmogged/moddedMC-rust/issues/397) Expose conditional native block transitions and game-event emission
   - [#398](https://github.com/devmogged/moddedMC-rust/issues/398) Expose native bonemeal event for vanilla blocks and dispenser use
   - [#399](https://github.com/devmogged/moddedMC-rust/issues/399) Resolve dynamic block tags in command predicates
   - [#400](https://github.com/devmogged/moddedMC-rust/issues/400) Native transparent blocks need exact render layer and same-block face suppression
   - [#406](https://github.com/devmogged/moddedMC-rust/issues/406) Expose native registered source/flowing fluids and bucket identities
   - [#408](https://github.com/devmogged/moddedMC-rust/issues/408) Support additive loot-table modifiers and recipe exclusions
   - [#409](https://github.com/devmogged/moddedMC-rust/issues/409) Expose native beacon beam color for custom blocks and panes
   - [#418](https://github.com/devmogged/moddedMC-rust/issues/418) Expose native actor hand, damage and item-spawn conversion hooks
   - [#425](https://github.com/devmogged/moddedMC-rust/issues/425) Expose successful content item placement with the live held stack
   - [#430](https://github.com/devmogged/moddedMC-rust/issues/430) Expose live recipe ingredient alternatives for native crafting
   - [#432](https://github.com/devmogged/moddedMC-rust/issues/432) Expose complete worldgen registry metadata and safe locator landing queries
   - [#439](https://github.com/devmogged/moddedMC-rust/issues/439) Expose canonical numeric item registry IDs to native mods
   - [#470](https://github.com/devmogged/moddedMC-rust/issues/470) feat(api): support composite stationary FE routing across owners
   - [#477](https://github.com/devmogged/moddedMC-rust/issues/477) Expose component-preserving native block loot transformation
   - [#480](https://github.com/devmogged/moddedMC-rust/issues/480) Allow pre-use content items to skip block interaction and continue placement
   - [#497](https://github.com/devmogged/moddedMC-rust/issues/497) Expose safe live lectern book snapshot and update for native mods
   - [#500](https://github.com/devmogged/moddedMC-rust/issues/500) Expose canonical item registry numeric IDs to mods
   - [#540](https://github.com/devmogged/moddedMC-rust/issues/540) Expose native player block placement and destruction permission vetoes
   - [#541](https://github.com/devmogged/moddedMC-rust/issues/541) Expose atomic multi-block entity transfer for native storage networks
   - [#542](https://github.com/devmogged/moddedMC-rust/issues/542) Expose playerless native block placement with survival and item context
   - [#548](https://github.com/devmogged/moddedMC-rust/issues/548) Host: guarded experience-orb debit for fluid XP collection
   - [#568](https://github.com/devmogged/moddedMC-rust/issues/568) Support fractional and entity-context native block shapes

   #439 and #500 overlap: reconcile one contract before claiming both. #270
   carrier allocation is distinct from #72 runtime widening. Existing
   engine/parity issues must be coordinated with W6.
2. **Playable survival engine parity** (buja order): E2 datapack worldgen,
   E5 mob AI/spawning/loot (follow Pumpkin's planned mob AI design), E6
   villagers/trading/raids, E7 vanilla redstone update order, E8 Nether/End/
   portals/dragon, E9 enchanting/brewing/anvils/smithing, E10 advancements/
   stats/commands, then E4 lighting.
3. **Unported BUJA mods, smallest first**: Create Copper and Zinc, Create
   Recycle Everything, Create Ultimate Factory, Simple Storage Network (#47
   already held), Waystones (#16 already held), Sophisticated Storage,
   Steam 'n' Rails (after Create trains), L_Ender's Cataclysm (check private
   branches/owner), Alex's Caves. Skip any mod with a sting-raider issue or
   branch; respect every other active claim too. Continue incomplete existing
   ports with their current owners; do not duplicate them.
4. **Companion**: C5 data-driven renderers and C6 GUIs/controls, so all ported
   content looks and works correctly in the official client.
5. **Whole-pack integration**: load every BUJA port together on one server,
   run one full-pack survival/restart scenario, and consolidate the client
   checklist. Full acceptance is not the sum of separate startup checks.
   Then enter the planned optimisation phase in ROADMAP.md.
