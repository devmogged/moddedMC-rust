# Backlog

Single queue and progress tracker. Evidence snapshot: 2026-12-03, `origin/main` at `2eb6e0018b57` (4,497 reachable commits). Reviewed current main history, merged PRs, open issue assignments and open PRs on 2026-12-03.
The snapshot is not a claim that all merged features pass release parity.
See [BUJA.md](BUJA.md) for source/version/license pins, [ROADMAP.md](ROADMAP.md)
for direction, [CLIENT-CHECKS.md](CLIENT-CHECKS.md) for owner checks and
[the execution playbook](ENGINEERING-EXECUTION.md#2-coordinate-changes) for claims. GitHub issue comments,
assignment and active branches supersede this dated table. Status means:
`done` = scoped acceptance recorded, `doing (who, #issue)` = active or held scope,
`todo` = not started or incomplete without a confirmed worker. A merged slice,
source code, unit tests, bot runtime, crash testing and real-client verification
are different evidence levels. No percentage extrapolation from commit count.


## Foundations

| ID / scope | Status | Result / remaining work |
| --- | --- | --- |
| F1 Engine fork / profiles | done | Pumpkin fork and separate engine workspace; pack profile and drop-in integration. |
| F2 Differential harness | done | Windows/Linux pack comparison (fc14f9eb), biome quart diffs (310a81c9), acknowledgement fix 2f07baa9 and harness docs #217; new parity cases still needed per system. |
| F3 Pack builder | doing (W7, #209/#212) | Local and prebuilt .mmc, cache and manifests; #209/#212 fix target libraries/resolution. Index/git sourcing and actual Pi deployment acceptance not established. |
| F4 Content model and ABI | doing (W2/W7, host requests below) | Registered native content, persistent IDs, assets/datapacks, versioned interfaces; #72/#113 widened runtime IDs; Generic food, block-item defaults and stuck movement #266 validated; remaining generic interfaces and client carriers tracked below. |
| F5 Pi benchmark | todo | No current 10-player Pi 5 p50/p95/p99 MSPT, RSS, disk and bandwidth run; after correctness. |
| F6 Drop-in mods | done | Chunky 1.5.66 checkpoint/dimension scenario #163; 4,225/4,225 chunks and restart/cancel. Historical drop-in radius 1000: 26.30s/587 MiB vs compiled-in 28.55s/602 MiB ([archived results](https://github.com/devmogged/moddedMC-rust/blob/87aea15d84631ade9ca093b36309bcb9b4fced88/docs/STATUS.md)). |

## Engine parity (E1-E11)

| ID / scope | Status | Result / remaining work |
| --- | --- | --- |
| E1 Audit | done | parity.md breadth audit; remaining differential fidelity belongs to individual systems. |
| E2 Datapack worldgen | doing (W6, #270) | Native deterministic biome-scoped feature registration merged in #924; Nether structure ordering fixed in #1100. Nullscape locate 12/12 and ruined portal starts 3/3; full BUJA decoration ordering and height parity remain. |
| E3 Architecture determinism | todo | No proven x86_64/aarch64 byte-identical chunks. |
| E4 Lighting | todo | Native per-state emission #279/#644 verified with light removal and restart; complete vanilla propagation parity remains. |
| E5 Mob AI, spawning, loot | todo | Native mob goals and pack spawns/loot landed (b6ae104c, e89aa363, #522). Survival comparisons cover Zombie pursuit and combat, Cow wheat-following, and hostile spawning in dark plains versus lit plains and dark Mushroom Fields. Wider spawn distributions still need coverage. |
| E6 Villagers/trading/raids | todo | Native merchant interface 8b22b026 and additive native trades #303. Survival checks cover taking a profession, buying bread with trade uses persisted, Java parity for breeding with player-placed beds, and the first raid wave after reloading Raid Omen. A generated plains villager retains its home POI across restart. A saved last-wave fixture verifies Hero of the Village before and after restart. The [Survival terrain case](../tests/scenarios/survival-raid-uneven-surface.txt) places the first live wave above the village, not inside the layer; its [stock Java witness](../tests/client/survival-raid-uneven-surface.txt) observes the visible Raid bar and wave on the raised surface. The [loaded glass case](../tests/scenarios/survival-raid-no-spawn-surface.txt) cancels instead of retrying each tick until the raid timeout when no safe location exists. A single raid spanning every wave and difficulty still needs coverage. |
| E7 Redstone | todo | Create redstone mode, moving links and vanilla interaction tests exist; vanilla update-order differential parity remains. |
| E8 Nether/End/portals/dragon | todo | [Survival progression checks](SURVIVAL-PLAYTHROUGH.md) cover Nether travel, generated fortress and bastion loot, bartering, Eyes, generated portal activation, dragon part damage and death recovery, outer-island gateway travel, and Elytra pickup from a generated End ship. A continuous route through naturally explored structures still needs acceptance. |
| E9 Enchanting/brewing/anvils/smithing | todo | Native portable anvil (4507d002), recipe choice and machine integration. Survival comparisons cover brewing and drinking extended Fire Resistance with a glass bottle remainder, the Sharpness II anvil cost, grindstone curse retention, and smithing that preserves damage and enchantments. The 26.3 client bought the first enchantment offer and verified the XP, lapis remainder and retained enchantment across restart. |
| E10 Advancements/stats/commands | doing (W6, #543) | Native recipe acquisition (#544/#552); #543 dynamic item-tag predicate, #399 command tags, #43 permission/command words remain. |
| E11 Generation speed | todo | Historical 2,601 chunks: 44.3s single thread, 4.9s on 16; optimize only after correctness, remeasure on Pi. |

## World and storage

| ID / scope | Status | Result / remaining work |
| --- | --- | --- |
| W1 Format comparison | done | Wave 5 ([mmc-engine#127](https://github.com/devmogged/mmc-engine/pull/127)): matched world 757,170 B in Pump v2 vs 7,847,513 B Anvil (9.65%); [BASELINE](perf/BASELINE.md#lossless-pump-v2-storage). Write/load timing still unmeasured. |
| W2 Compact format | done | Pump v2: range-coded block states and light, heightmap deltas, columnar NBT, best-of zstd/deflate ([mmc-engine#127](https://github.com/devmogged/mmc-engine/pull/127)). |
| W3 Deduplicated snapshots | todo | Agent FastCDC file chunks, backup/restore/GC and transactional fixes #213, 490bab96; real-world dedup and chunk-level format still unverified. |
| W4 Anvil round trip | doing | Vanilla fixture lossless: export matched 1,697/1,697 decoded records and stock Java reloaded it ([world converter](perf/BASELINE.md#matched-storage-fixture)). Modded-content export/import remains. |
| W5 Chunky | done | W9 #160 closed, #163: 9 tests, 50/4,225 checkpoint, 4,225/4,225 finish, dimension and cancellation. Alternate patterns/rate controls and region cache limitations documented; Pi bench after ports. |
| W6 Untouched chunk elision | todo | Wait for E3 deterministic chunk proof. |

## Companion and network

| ID / scope | Status | Result / remaining work |
| --- | --- | --- |
| C1 Handshake / distribution | todo | Protocol 1 + mandatory companion e1beea72, Fabric build #60/#62 (13 tests), packaged release 8c0a078b; full official-client compatibility still needs owner checks. |
| C2 Content-hash assets | todo | Verified manifest/cache and download; #551 exact New Age/Create asset pack; cache bound a893ed01; real-client reload/pack integration acceptance remains. |
| C3 Chunk cache | todo | No complete negotiated hash cache for chunk data; after correctness. |
| C4 Compression | doing | Companion-negotiated streaming Play DEFLATE, compact chunks v4 and motion/keepalive elision cut wire traffic to 9.01% (stationary) and 9.35% (Create factory) of earlier moddedMC and 45.3% below vanilla while exploring (Wave 5, [BASELINE](perf/BASELINE.md#post-join-network-and-ram-32-buja-archives-companion-flags-4095)). Packet zstd/dictionary not adopted. |
| C5 Data-driven renderers | doing (sting-raider, #199) | Native mob model/keyframe delivery e89aa363/f891f3d3, worn rigs and dragon visuals; Create/other port geometry, moving structures, animation and stock-client acceptance remain. |
| C6 GUIs, HUD, controls | doing (Noel-Alex, #1038) | Pack screens, actions and keybindings (#48, 1b48b007), item command tooltip #265, wide count sync 9c86bd50, native menus; general value boxes, goggles #563 and port UI/particles remain. Placement presentation [#2094](https://github.com/devmogged/moddedMC-rust/pull/2094), logical shapes [#2010](https://github.com/devmogged/moddedMC-rust/pull/2010) and private mesh lighting [#2007](https://github.com/devmogged/moddedMC-rust/pull/2007) await integrated client checks. |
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
| Alex's Caves | Noel-Alex | in progress | [#2093](https://github.com/devmogged/moddedMC-rust/issues/2093) tracks the 2.0.2 port. Galena crafting, cooking, construction, iron ore, Energized Galena, Neodymium Ingots and their storage blocks, Scrap Metal, Magnetic Activators and the Azure and Scarlet Magnet field and range mechanics, and Heart of Iron are available. Magnetic Caves now select its underground biome and generate Galena strata and Galena Iron Ore. Galena Spires can be crafted and placed standing, hanging or waterlogged. A Cave Codex and eight paper craft a reusable Cave Map that charts its tagged cave biome. Magnetic Caves also generate both Neodymium deposits and Metal Swarf. The Ferrocave can be located and generates a carved chamber across chunk boundaries. Players can translate a cabin tablet and paper at the Spelunkery Table and spend the resulting Cave Codex on research for that biome. Construction blocks, stairs, slabs and walls now span all six caves, with release recipes, drops and tags. Candy Cavity masonry and all sixteen Rock Candy and Radon Lamp colors are registered. |
| Alex's Mobs | sting-raider | doing (sting-raider, #207) | Crow, raccoon, mimic octopus merged (4d0b5bc0/f1927f79/794f5c22); remaining species, AI, models and client parity. |
| Chunky | W9 | #160 closed | 1.5.120 commands, patterns, progress, automatic resume, map export and trim. Checked wildcard start in the 26.3 client, 4,225 chunks after restart and Pump/Anvil trim. The region API reports terrain status only. It cannot distinguish outdated or unlit full chunks for the Java rescan policy. |
| Corpse | Noel-Alex | done (#31) | Durable expiry, access and moderator history #2118, release poses and smoke #519, retained inventory #2814/#2820. Release recheck: 18 headless scenarios, including buoyancy and both void settings, 188 real-client steps, four crash boundaries. [Evidence](https://github.com/devmogged/moddedMC-rust/issues/31#issuecomment-7543495466). |
| Create More Recipes | W3 | doing (W3, #69) | Snowman cooler, block spout and smithing press landed, #208 retry; remaining fan/processing integration and all 9 recipes against release. |
| Create | Sol; W4 #70; W5 #71 | doing (Sol/W4/W5, #30/#70/#71) | Kinetics, contraptions, belts, boilers, trains and mail (#472), packages/chain spans #555, displays/controls #520. Loose Mechanical Press inputs and all recipe outputs survive interrupted saves (#108). All 16 sail colors, both cardboard blocks and five released foods are registered. Trains, palette/doors #13-#42/#58/#64/#66 and client checks remain. Follow up on lit burner client and CEI checks [#1808](https://github.com/devmogged/moddedMC-rust/pull/1808), support-face geometry [#1919](https://github.com/devmogged/moddedMC-rust/pull/1919) and Creative Crate offhand handling [#1049](https://github.com/devmogged/moddedMC-rust/pull/1049). |
| Create: New Age | Port lead | doing (#68) | 36 blocks, 18 items, 652 states and 55 recipes. The eight Ponder families and five focused playback checks passed on the 26.3 client. Verify remaining energy routes, assembly, lighting and machine presentation. See [client evidence](CLIENT-CHECKS.md#create-new-age-120---owner-client-acceptance-68). |
| Create: Central Kitchen | Sol fd | done (#2102) | Pinned 2.6.2b. All ten scoped acceptance rows are on main, including package delivery, arm transfers and portions, cutting recipe conversion, stripping, burner heat, client presentation and all five Ponder guides ([#2981](https://github.com/devmogged/moddedMC-rust/pull/2981)). Final native scenarios 10/10; real-client guides 247/247 plus 306/306 Createaddition regression steps. [Evidence](https://github.com/devmogged/moddedMC-rust/issues/2102#issuecomment-7583803606). |
| Create: Copper and Zinc | W6 | done (#1209) | Pinned 2.0.0; all six mixing/crushing/milling recipes, three survival/restart scenarios and real 26.3 client material models verified (#1248). |
| Create: Enchantment Industry | Port lead | doing (#69) | Fabric 2.5.4. The machine lightning success, failure, Classic and crash scenarios passed. The printer and Blaze machines have [client checks](CLIENT-CHECKS.md#cei-printer-issue-69). Remaining work includes printer variants, hyper-enchanting, dependency recipes, fluid presentation and integration checks. |
| Create Recycle Everything | W6 | done (#1211) | Pinned 1.0.2: 162 crushing recipes, three reassembly recipes, 45 source tags and three custom items; crushing/reassembly restart scenarios and 64-step real-client inventory/crafting scenario pass. Base Create diagnostics tracked by #1173. |
| Create: Ultimate Factory | W6 | done (#1210) | Pinned 2.2.4; all 37 recipes and two tags, five processing/restart scenarios, Recycle overlap regression and 153-step real-client processing/collection pass with #1173 candidate. Core Create presentation defects separately tracked by #1394 and #1405. |
| Create Crafts & Additions | W1 | done (#67) | All 15 scoped acceptance rows verified; merged-main placed-wire and Ponder suite 1,467/1,467 client steps and both native wire scenarios passed. Moving contraption geometry #1575 and optional integrations/crash-only gaps #2751 remain separate. [Release ledger](https://github.com/devmogged/moddedMC-rust/blob/775113bd1f91d048b1f580647cab7483f46c5588/docs/ws/createaddition-1.7.2.md). |
| Curios API | Noel-Alex | on main (#2852) | 17.0.2+26.3 (NeoForge). The `curios:accessories` service (#2900) exposes equipped stacks and excludes cosmetics. [Checks](MECHANICS.md#curios-api) cover Storage Network, Sophisticated Backpacks (#204), Create goggles, Corpse and the Quark Totem of Holding. Rendering and screen parity remain open. |
| Easy Villagers | sting-raider | doing (sting-raider, #195) | Native merchant, editable Viewer, optional release screen art and station presentation are implemented. Integrated survival, replay and real-client acceptance remain. |
| Epic Knights | sting-raider | done (#193, #3374) | [10.18 release checks](../mods/epic-knights/README.md#release-parity-checks) cover all 461 registered items, a working example for each of 453 recipes, combat, shield behavior and armor visuals. Compared the Fabric 26.3 companion with the original client (#2714, #3388). |
| Explorer's Compass | Noel-Alex | #34 closed | Paid structure search, imported structure starts, persistent tracking, worn needle and authorized landing. |
| Farmer's Delight | Sol fd | done (#18) | 1.21.1-1.3.4. [All 39 acceptance checks](https://github.com/devmogged/moddedMC-rust/issues/18) passed, including cookware, nourishment, world generation and the Java recipe book. Release checks cover all 140 standard crafting recipes with crop crates enabled and all 28 vanilla cooking recipes (#3358, #3379). Steam motion and fading remain tracked in #2788. |
| L_Ender's Cataclysm | COS W3 | doing | Private port on devmogged/mods-private `main` (asset licenses): bosses, structures and equipment for 3.33. |
| Legendary Monsters | Sol Survival | doing (#35) | Added the 2.2.4 encounter block and equipment catalog, recipes, tags, and the released chest and creature loot tables. Soul Candle landed in #2285. Encounter behavior and missing mobs are still in progress. |
| Lootr | Noel-Alex | done (#36) | 1.26.43.126. Three concurrent private views, carts, frames, End ships, Quark variants, team inventories and crash recovery. [Client checks](CLIENT-CHECKS.md#lootr-12643126-36) list remaining visual comparisons and optional Jade behavior. |
| Musket Mod | sting-raider | doing (sting-raider, #191) | Native projectile/reload and #249 Quick Charge fixes on main; release item models and audio staged on `ws/m-musket-5`. Integrated server/client acceptance pending. |
| Nature's Compass | Noel-Alex | #34 closed | Paid biome search, full configured search history, persistent tracking, worn needle and authorized landing. |
| Polymorph | Noel-Alex (#63) | doing (#63) | Persistent choices, conflict scanning and exact [server transfers](../tests/scenarios/polymorph-station-transfer.txt) across seven menus. [JEI](../tests/client/jei-server-recipes.txt) transfers server crafting and furnace recipes, including duplicate crafting results. Optional viewer and third-party compatibility checks remain (#2697). |
| Quark | Sol Quark | doing (Noel-Alex, #2092) | 4.1-489 pinned; compressed/wood/stone palette, paper walls #459; 163 source modules, 144,098 measured release states; host properties #279/#644, directional placement #293/#912 and native biome-scoped generation #302/#924 merged. Utility item overrides, recipe unlocks and eleven variant ladders have survival and restart coverage. Endermosh acquisition also passes survival, restart and real-client scenarios. Journeyman mason offers provide limestone, jasper and shale in survival. Ten vanilla-leaf carpets pass survival and Java 26.3 restart checks. Auto-walk passed Java 26.3 movement, cancellation and reconnect checks. Elytra indicator passed Java 26.3 armor-bar, durability and restart checks. Double doors and stacked gates pass survival, restart and client sound checks. The Back key passed Java 26.3 mouse, keyboard and reconnect checks. Survival and restart checks cover 14 Myalite variants, 36 Corundum blocks, sheets and clusters, and 21 Ashen, Azalea and Trumpet planks, slabs, stairs, bookshelves and ladders. Raw and cooked crab legs round-trip through cooking, saves and consumption. The Java 26.3 client verified the crystal models, position tint and crab items. Remaining default modules tracked in #2092. |
| Recruits | sting-raider | doing (sting-raider, #205) | Native recruitment, equipment and combat code on main; full orders, AI, config and release/client acceptance. |
| Refined Storage | Sol storage | doing (#46) | Fabric v3.2.1 grids/autocrafting, controller #556, security #559, mixed fluid disks #562, network bridge, automation, Constructor #542 and #540/#541, and Exporter journaling #2086. Relay pass-through, Manager pattern editing, Portable Grid disk and power retention, and Interface stocking and transfers have restart coverage. Client presentation and remaining cross-dimension and automation cases are tracked in #46. |
| Siege Weapons | sting-raider | doing (sting-raider, #202) | Native projectiles/ignition 39ca697b and release sound/inventory; complete equipment/impact/restart/client verification. Large SavedData archives [#2176](https://github.com/devmogged/moddedMC-rust/pull/2176) need the integrated cart removal and recovery scenario. |
| Simple Storage Network | Noel-Alex | doing (#47) | Native 26.1.2-1.13.2 content, linked storage, automation and Curios remotes (#2900). Receivers connect menus, Cradles and machine cables across dimensions. Terminals and remotes use the release grids. Four filter screens support sample editing and the IO cables accept operation counts. Remaining [menu differences](MECHANICS.md#simple-storage-network) include upgrade movement and the Crafter pattern view. |
| Small Ships | sting-raider | doing (sting-raider, #198) | 2.0.2 dockyard discovery, cargo transfers and mooring restart checked. The 26.3 client exercised the oak cog, banner, fence and wind. Wreck recovery, remaining integration and visual checks stay open. |
| Sophisticated Backpacks | sting-raider | doing (sting-raider, #204) | Linked storage, six portable cooking variants, anvil, void/compacting/infinity, loot and dye; d56f096a remaining portable/upgrade and client parity. |
| Sophisticated Storage | Sol storage | doing (#2091) | Pinned 26.3-1.5.137.2257. Normal barrels and single chests in twelve wood variants and six tiers, portable shulker boxes in all six tiers, tier recipes including copper to iron, dyed vanilla shulker conversion, comparator output and hopper transfers. Packing Tape seals barrels and chests and preserves their inventories through crafting-table upgrades. All six normal barrel tiers can switch between standard and flat lids. Limited Barrels I through IV have all six tiers, with front transfers, count displays, count dye, hopper support and tier upgrades. Adjacent matching chests join, split and upgrade together. Controllers deposit matching items into adjacent or tool-linked storage. Hoppers insert and extract through controllers. Storage I/O, Input, and Output route items through adjacent or explicitly linked controllers. Dense storage asks players to pack or sneak before spilling its contents. Barrels, Limited Barrels and shulker boxes support stack upgrades through Omega, downgrades and installed-tier conversions. Limited Barrels can use all of their tier's upgrade slots for stack upgrades. The Storage Tool locks network inventories, remembers the item type in locked drawers, and toggles lock and count visibility. Six individual tank tiers support bucket exchanges, sided fluid automation, comparator output, portable fluid contents and tier upgrades. Controllers and storage ports route fluids through adjacent or linked tanks, including through wooden Storage Connectors. The Storage Tool locks tanks directly or through a controller. The stock menus sort across inventory pages by name, mod, count, or item tags and retain the selection through restart. Basic and Advanced Filter Upgrades support saved samples and input/output filters. Tank columns, remaining storage upgrades, settings and full client screens are open. |
| Steam 'n' Rails | Noel-Alex | in progress | [#2224](https://github.com/devmogged/moddedMC-rust/issues/2224). Forge 1.7.3. Fifteen standard-gauge materials with Survival recipes and saved placement, including collision-free uncased Tieless. Mixed-material crossings preserve both routes and return both tracks. All 32 colors of the 18 full-cube Locometal styles have placement, drops and released crafting and stonecutting data. The Mechanical Saw runs the Locometal recipe. The Java Stonecutter menu needs [#2116](https://github.com/devmogged/moddedMC-rust/issues/2116). All 16 Conductor's Cap colors can be assembled, dyed, worn and saved. Conductor entities, paint, connected textures, shaped palettes, casing, additional gauges, rolling stock and schedules remain. |
| Waystones | Noel-Alex | doing (#16) | Generic placement and travel interfaces are separate from the private release port, targeting 26.3.0.4 (#2703). Public distribution awaits the decision in #16. |


Saints Dragons (outside the 33 BUJA rows): sting-raider, doing (#188-#201, #145, #246/#247); native species/riders/combat/rigs/screens merged, movement, perception, breath, projectiles, abilities, family/config and visual parity remain.

## Next

Free workers take the first unclaimed, dependency-ready host request, then continue in the listed order. Check live issues and branches before claiming. W7 and W2 own separate host claims. Host and API behavior must remain generic.

1. **Host API requests.** Post new requests on [#2770](https://github.com/devmogged/moddedMC-rust/issues/2770). Still open:
   - [#418](https://github.com/devmogged/moddedMC-rust/issues/418) Expose native actor hand, damage and item-spawn conversion hooks — doing (sting-raider).
   - [#883](https://github.com/devmogged/moddedMC-rust/issues/883) Host: expose real lightning strikes and generic rod lookup — Noel-Alex, sting-raider.

2. **Playable survival engine parity**, BUJA order: E2 datapack worldgen, E5 mob
   AI/spawning/loot (follow Pumpkin's planned mob AI design), E6 villagers/trading/
   raids, E7 redstone with vanilla update order, E8 Nether/End/portals/dragon,
   E9 enchanting/brewing/anvils/smithing, E10 advancements/stats/commands, E4
   lighting.

3. **Finish the BUJA ports.** Every BUJA port now has a crate; what remains per mod
   is in the Ports table above. Skip sting-raider issues/branches and honor all live claims.

4. **Companion client**: C5 data-driven renderers and C6 GUIs for correct official
   client appearance and interaction.

5. **Whole-pack integration**: load every BUJA port together, run one full-pack
   scenario, and consolidate the client checklist.
