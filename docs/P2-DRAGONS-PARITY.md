# Saint's Dragons 0.9.88 parity checklist

Ivy's underwater breathing and owner-follow goals steer toward the live target
and slow down near it. Breathing aims above the water column from Ivy's current
height. Combat pursuit still uses a swim route. Java: `IvySwimGoal.java` and
`AsyncSwimController.java`. Focused tests cover surface height, arrival and
speed easing. In-game verification remains pending.

Ivy's water clutch placement, cooldown and cleanup pause while she is downed.
Tests cover the 22 active ticks before cleanup, the 80-tick reuse delay
and resumption after revival. Java: `IvyTheDragonMerchant.java:1965-1966,2111-2191`.
In-game verification remains pending.

Ivy holds position with a movement-only goal at priority 1 while her merchant
menu is open. Closing the menu releases the goal before dialogue resumes.
Unit coverage checks that a close for the correct merchant ends the active
trade. Java: `IvyTheDragonMerchant.TradingStillGoal`. In-game verification
remains pending.

Volitans burrow movement and both exit dust bursts use the released Dragon
Dust particle with the original asset pack. Asset-free packs retain vanilla
clouds. Java: `VolitansBurrowAbility.java:277-316,458-486`. Tests cover the
exit particle counts, placement and motion. In-game verification remains pending.
The terrain debris also uses the normal 32-block viewer range for each
particle, measured from the viewer's block center. Unit coverage checks the
distance boundary.

Ignivorus magma pillars now send a burst of 64 directional embers on the first
active tick at the released height and spread. Asset packs render the released
full-bright ember sprite with randomized lift, lifetime and size. Asset-free
packs use small flame.
Java: `IgnivorusMagmaPillarEntity.java:146-177`. In-game verification remains pending.

Volitans renews the moving breath sound every 800 active ticks while the
ability continues, for both AI and rider attacks. The existing one-shot cues
use the shared audio durations. Unit coverage checks the renewal boundary.
Java: `VolitansBreathLoopSound.java` and `VolitansBreathSoundController.java`.
In-game audio verification remains pending.

Dragon combat retains a player source and redirects to its outermost living
mount through the passenger chain, refreshing when the player changes mounts
or dismounts. Both source and mount must be valid enemies
(`DragonEntity.java:2458-2494`, `DragonTargetingHelper.java:20-30`).
Regression coverage added; live verification pending.

Shared dragon combat target selection now excludes village defenders as well as
trusted allies, including captive retention and Raevyx beam checks, following
DragonEntity.canTarget and DragonTargetingHelper.isVillageDefender.
Regression coverage added; live verification pending.

Hatchlings and live-born juveniles now save their weighted adult texture variant
at birth, with the released Cindervane piebald and End Varasuchus overrides.
Juvenile visuals remain gender-only; the Codex and appearance tools can use the
pending adult variant before maturation, and feeding or natural growth reveals
the saved variant at the age boundary. Legacy special-variant growth records
remain supported. Regression coverage added; live verification pending.

Atroxiia now selects the released female death loot (12% egg chance) while
retaining an empty default base table that datapacks can override. Male
Atroxiia have no released base entity loot. Regression coverage added;
live verification pending.

All seven egg-dropping species now reference the released
`gameplay/dragon_drops/*_female_death` tables from their default female
death loot wrappers, so datapacks can replace the egg roll independently
of the base table. Batch 7 adds the host hook that also queues the female
bonus after an explicit base loot override. Moop's extra drop uses the same
independent roll.

Chest loot entries with a resolved chance of zero contribute no pool, matching
`FabricLootTableModifier.java`. Unit coverage checks the base chance and
the chance resolved from a dragon profile. In-game verification remains pending.

Cindervane, Raevyx, Ignivorus and Volitans juveniles now have zero flying
speed, including legacy saved juveniles; maturity restores the configured
adult base. Nulljaw keeps its configured flying speed even as a baby, as
specified by DragonEntity.applyConfiguredFlyingHealthAndArmor and
Nulljaw.applyConfiguredAttributes. Focused regression coverage; live
attribute and growth verification pending.

Interrupted sleep releases the saved owner command when the temporary stay
order is still present, preserving an explicit replacement order. Owner follow
goals also yield throughout sleep. Ignivorus and Volitans expire lost movement
and pitch-mode releases using the companion's held-input lease. The Rust
owner order combines the Java command and ordered-to-sit fields, so releasing
the temporary lock restores the saved order rather than retaining a stuck sit.
Focused regression coverage; live rider and sleep verification pending.

Sleep entry now checks both incoming and outgoing combat timestamps for the
released 600-tick exclusion and follows the owner's bed only at natural night
(`DragonSleepComponent.java`). Focused regression coverage; live verification pending.

On startup and `/moddedmc reload`, Saint's Dragons reads the three server TOML
settings files and the local JSON overrides in `server/dragon_attributes/`.
The reload publishes the settings and overrides together after successful
parsing. An unreadable or malformed file rejects the candidate and preserves
the live configuration. Deleting a file restores its default values or
datapack profile. Gameplay, custom spawning, Ivy restock timing, runtime armor
bonuses and dragon profiles use the refreshed values. Registered item
components, native spawn tables and structure sets require a restart.

Dragon attribute profiles merge numeric and boolean extras independently.
Datapack `extra_booleans` fills absent boolean settings. A legacy server-local
option can override a datapack default when the local file omits its modern key.
The migration runs in memory. Unit coverage checks precedence and rejection of
a malformed section. Java: `DragonAttributeConfig.merge` and
`DragonAttributeConfigLoader.backfillExtraBooleans`. Live reload verification
remains pending.

Ignivorus bite, roar, body slam, wing swipe, stomp and leap impact now start
their multipart animation clocks at the corresponding ability event. Wing
and stomp keep the side selected at admission. Leap queues impact on the
first close descent or on contact if the descent did not trigger it. The
server stores simultaneous triggers independently by controller. Java:
`IgnivorusCollisionState`, `Ignivorus.handleLeapMovement` and the matching
ability classes. Fireball snapshots its ground or aerial pose at each charge
stage and release. Skyfall starts its chosen pose at activation and stops it
on interruption. Some movement and interaction clips still use sampled state.
Live collision and clip verification is pending.

Landing scans start at the released heightmap/reference bound and stop at
the first solid or fluid cell. The touchdown footprint requires sturdy dry
support or two layers of source water with no fluid above. Java:
`DragonFlightSpace.findLandingGround` and `DragonLandingSites.isWaterSurface`.
Focused unit coverage checks height and fluid admission. Live landing
scenarios remain pending.

The reference is the official Minecraft 1.20.1 Fabric JAR from [Modrinth](https://modrinth.com/mod/saints-dragons/versions), SHA-256 `1093be9e314248646162bf8362e30cee63f6c6ed57d1f6590ce784cc69aee532`. REA archive evidence `ev_dbd7214a5094dcb802068d8f9430b4c66b34d51a471a6633edef19c6136ff959` identifies the package and enumerates its members. The matching MIT source revision is `13aeb2eb2c820fbd89b519946d4c3a7f563b7ad4`. The user confirmed Leon Saint's permission for this port to use the upstream assets.

The JAR contains 3,781 files, including 1,712 compiled classes. The full member inventory and 254 sound event IDs are in the worktree's `target/saints-dragons-parity/`. Static inventory establishes the files and release definitions. Behavior needs source or bytecode tracing and a scenario on both releases.

## Gameplay

Stegonaut, Atroxiia and Varasuchus use the native side dismount search with
live widths, rider handedness and pose clearance. The mounted flight controller
for Cindervane, Raevyx and Ignivorus now owns displacement and velocity during
air travel. Native block contacts still run after the move.

The seven internal advancement icon items from ModItems are registered separately from the 101 player-facing creative entries. Their original models are used with the asset pack; the asset-free build uses vanilla icon models.

The companion exposes the eight released rider keybinds through a generic
versioned player-action interface, including held and released phases. The
[headless protocol smoke scenario](../tests/scenarios/p2-rider-actions.txt) checks
registration and absence of rider callbacks for a stock client. The dragon
callbacks route mounted input to species controllers. Mounted vanilla attack/use and the four
movement double taps (300 ms) now reach those callbacks without extra keybinds;
the server confirms mod-mob mounts and the companion suppresses vanilla attack/use.
Live companion rebinding and ability execution verification remain pending.
[Built-in registration scenario](../tests/scenarios/p2-rider-mouse.txt) checks the
six subscriptions.

| Area | Current P2 coverage | Remaining parity work |
| --- | --- | --- |
| Adult creature roster | Fourteen creature types with carriers, saved identity, spawn eggs and released adult base attribute values. The Draconian Swarm egg spawns a Latcher, Winged and Whettled together. Swarm weighted 26-neighbor flight route search with Pellucida exclusion, target selection, retaliation and species-specific combat with bite, pull, dive, claw and horn charge. Ivy trades from the released table, has persistent companion inventory, recruited melee and dash attacks, inventory totem self-rescue, lethal-hit downed entry, dialogue resumption after trading, saved downed/revival counters, owner offense targeting, milk and cooked-food recovery, inventory Mending, venom arrows, portable binder aura and named-tag refusal; four flying dragon species have a falling-owner interception and mount controller; juveniles and Ivy scan for actively playing jukeboxes | Ivy's original inventory UI, exact combat retreat, water clutch and projectile combat, carrier-specific flight movement collision, spawn edge cases and attribute presence; exact rescue flight and landing, exact Ivy dance eligibility and Ivy chatter (see ranked gaps below) |
| Movement and lifecycle | Shared ground AI, baseline flight and swimming, Cindervane wild ground and aerial pack following with formation slots, bounded asynchronous flight route search, and parent following, maternal and pack defense, ground drinking and companion drinking animation, and released Moop idle, swim, fast swim and on-land animation selection, Mossback passive goals, capture/throw, toxin, fall and poison immunity, pufferfish breeding and baby growth, released gender and skin selection for adult spawn eggs and wild spawns, and natural spawning in the released biome pools for Cindervane, Atroxiia, Nulljaw, Moop and Mossback, the custom Raevyx storm, Stegonaut lush cave and Volitans underwater spawners, and Raevyx autonomous clear/rain/thunder flight decisions, cruise and dive targets; event-driven hearing, scent assessment and retained target search | Raevyx assigned-parent checks and exact flight/landing navigation; per-species brains, navigation, growth and breeding; Cindervane water escape and water chase; released flight tactic selection, combat learning and exact sensory recognition, awareness and investigation |
| Combat | Cindervane autonomous and mounted bite, double bite, slash grab, magma volley and held fire body with live furnace cooking, with rider crash damage, griefing-gated fire ignition and nine-block crash imprint, and flex. Raevyx retaliation, bite with attributed chain lightning, armor-aware horn gore and ground rend, dash, collider-ray lightning beam, roar, storm with independent weather timers and natural-thunder provenance, and timed supercharge, and inferred rider dive impact, plus mounted abilities and control locks. Atroxiia mounted melee, frost abilities and slither, autonomous melee, underwater bite, major attacks, Frost Impact effects and native freeze requests, Frost Walker water freezing, block raycast attack gating and quake-to-Gungnir follow-up selection. Ignivorus rider fire breath, charged fireball, Skyfall and melee; partial ground combat with retaliation, fire immunity, melee and ranged attacks, cooldowns, Skyfall phase transition, owned controlled fireball projectiles with charge-scaled explosions and separate direct/causing sources, and timed magma pillars with independent damage, fire and knockback, released magma/amethyst animated pillar models and procedural Raevyx lightning arcs. Volitans mounted bite/gore, breath, orb, burrow, ultimate, dash/dodge and AI bite, claw, horn gore, water/poison breath, owned controlled poison-ball projectile carrier, poison clearing, roar and burrow approach/exit attack. Stegonaut mounted melee, ground eating, chained ground slam with independently timed amethyst pillars and AI bite, attributed chin slam, retaliation, owner defense, nearby pack and baby protection, and tame owner and portable binder buff auras with effect removal. Varasuchus mounted melee, tailguard parry, dash, phase shift and AI bite, phase-two bite, horn gore, claw, tail sweep, slash barrage and phase transition, horn armor penetration, armor-compensated tail sweep, resistance-aware horn knockback and land attack visibility. Nulljaw mounted bite, teleport and cloak, autonomous bite, aerial pack attack runs, retaliation, shulker-owned bullet interception with shooter target sensing, and saved cloak cleanup. Worldroot deals 1.5? direct melee damage to the eight dragon types, Blood Tempest deals 3? to Raevyx, and Dragonlord deals 5? to Ignivorus | Raevyx exact aerial combat tactics; remaining per-species combat, exact Ignivorus targeting and airborne abilities, general projectile impact cancellation and exact custom dimensions, persistent nonliving pillar entities, exact ability/status/damage behavior, AI targeting and terrain effects; Nulljaw exact aerial interception and flight pathfinding; Varasuchus exact eye-height sensing; Volitans exact projectile dimensions, flight persistence, exact rider physics and navigation; Atroxiia exact eye heights and body collision checks, exact rider behavior |
| Taming and riding | Cindervane feeding, ownership, orders, saddle, two seats and flight controls; mount profiles for all eight dragons with saddle, age, happiness, ownership checks, neutral seat anchors, animated companion rider locators and safe dismount candidates; stun taming and tame healing for Atroxiia, Ignivorus, Raevyx and Volitans; Stegonaut food taming and the Varasuchus rodeo; tamed Varasuchus food healing and wild roost sleep refusal; breeding and egg laying for Atroxiia, Cindervane, Ignivorus, Raevyx, Stegonaut and Varasuchus, underwater eggs for Volitans and live birth for Nulljaw; the Creative Dragon Taming Meal sets persistent ownership on the eight dragon species; hunger, happiness decay and slowdown, roster melee attribute scaling, juvenile food taming, growth feeding and raw-moop stunting including Nulljaw; Codex hunger, gender, brushing and biome display, physiology/ecology companion screens and manual entry removal; direct saddle/chest attachment, managed rider cargo and ordered equipment removal for Cindervane, Atroxiia and Stegonaut with binder persistence and death drops; destroyed filled binder Codex cleanup; grooming hurt clips and roost damage wake-up reactions; breeding XP, stats and live advancement context, credited hunting and fresh-drop eating, owner-bed sleep and hearing-driven sleep disturbance | remaining breeding movement and predicate edge cases, exact sleep pressure and disturbance parity; exact rider inventory screen, key interception and live attachment transitions, and additional cross-dimension recall behavior; exact rider movement and timing; Cindervane exact projectile physics, custom crash explosion and dragon-specific griefing settings |
| Items and creative menu | 101 registered player-facing items, including the Draconic Crucible, the Ignivorus Incubator, six ore and storage blocks, Draconian Pellucida, and two Creative appearance tools. The companion lists all 101 in the **Server Mods** Creative tab in release order. Normal and golden brush scale drops and happiness recovery, the shared ten-tick brush cooldown, Scale Plucker, recipes, wear and persistent regrowth. Bucket of Moop with capture, restart persistence and release, Moop and Mossback foods, Hearty Dragon Meal nutrition, the Tideguard and Searing potion effects, both music discs, seven hatchable dragon eggs, the Arrow of Venom, and eight dragon binders with the released recipes, models and tooltips, and a companion Codex physiology/ecology reader with owner-scoped entry removal. The full Dragonlord set's fire, blast and short-fall immunity and the Dragonlord sword's fire on hit, and full Draconian armor swarm pacification with retaliation; Dragonlord double jump, fall-flying and companion acceleration, landing shockwave with native owner/ally filtering, Blood Tempest directional dodge and eight-tick invulnerability, Dragonlord sword R with native cooldown and independently ticking magma pillars and Blood Tempest katana collision-limited dash and successful melee-hit chain lightning with the released red procedural arc | Custom fissures, worn armor models, and remaining equipment components (including Blood Tempest afterimages and camera impulses) |
| Blocks and progression | Six ore and storage blocks, compaction recipes, partial food and loot, a persistent Draconic Crucible with the released companion GUI, explicit start, processing locks, fuel routing, live shared slot refresh, facing, processing-dependent lit state and transition sounds, vanilla hopper/dropper automation, and released recipes, including the Ignivorus Incubator, natural Deepslate Worldroot and Dragonheart ore, the End Nucleus structure, both dragon roosts with their sleep anchors, Cindervane and Raevyx egg trampling, Ivy?s house with renamed grass and chain decorations and migrated banner, skull, bookshelf and framed egg NBT with styled names, all 84 advancement definitions including recipe rewards, Tactical Nuke crash, Fire Hydrant ([combat_volitans.rs](../mods/saints-dragons/src/combat_volitans.rs)), approximate Raevyx dive exit ([combat_raevyx.rs](../mods/saints-dragons/src/combat_raevyx.rs)), post-hit baby advancement ([combat_varasuchus.rs](../mods/saints-dragons/src/combat_varasuchus.rs)) and cooking with a fire dragon triggers and engine recipe unlock support, Folded Horizon recipe predicates, potion-specific brewing take criteria, and Pellucida hardness, slime sounds and swarm path clearance | Exact trigger parity for Raevyx dive exit and hitting a baby; Crucible block animations and processing loop sound, Ivy's rotated painting facing, and Pellucida swarm-specific native movement collision |
| Audio | 259 released recordings and event definitions in the asset build, Cindervane action cues, hurt and death cues including Moop's inherited generic sounds, adult dragon ambient and feeding profiles, swarm ambient calls, entity-bound one-shot dragon vocalizations, movement clip footstep and flap cues, flight transition cues, timed and looping entity audio, keyed stops and carrier sound suppression. A connected bot verified Cindervane, Raevyx and Mossback before the entity-bound changes. A Java 26.3 client with no companion verified Bleeding Bolt and Mossback Music playback and ejection | Exact client animation keyframe playback and overlapping vocal animations, full per-ability cues on the remaining combat and Ivy controllers, exact flight state transitions, exact mouth anchors and loop replay for late trackers |
| Presentation | Adult and eight dragon juvenile rigs in the Fabric companion, gender and skin changes, model/animation switches on growth, food item particles, released fireball/orb/spine rigs, textured breath and lightning beam layers, frost/impact/dash sprites and Nulljaw cloak visibility | Overlays, remaining custom particles, exact camera-facing beam and projectile renderers, equipment visuals, remaining screens and translations |
| Integration | Versioned mod interfaces; the companion is required when loaded mods require it; server startup spawn weights, group sizes, species switches, griefing and fire ignition switches, and Ivy trade interval; merged datapack Ivy trade sources and reload-aware offer refresh | Remaining third-party integrations, attribute and ability configs, other gameplay switches, networking, and an upstream oracle for every mechanic |
| Global dragon allies | Owner-scoped save-wide UUID list (ten players), Codex typed-name add/remove through the companion, typed /dragonally commands with server-wide lookup, shared dragon and Ivy combat trust, and ally buff eligibility; Codex rig portraits, ecology item icons and brushing animation | cross-dimension Codex discovery; client visual verification |

The companion now renders release-textured Ignivorus fire breath, Volitans water/poison breath, red/gold Raevyx beam layers, ice and impact/dash sprites, and released Cindervane fireball and Volitans orb/spine geometry on short-lived displays. Nulljaw cloak hides the body rig while preserving rider seat sampling. Display leases and hurt overlays use the world game clock, so frozen game ticks do not consume their lifetimes. The [ribbon scenario](../tests/scenarios/p2-vfx-ribbons.txt) exercises breath display creation, frozen lifetime preservation and cleanup after stepping the game (pending validation). Exact original particle emission, camera-facing and scrolling beam layers, projectile texture animation and native carrier visibility/collision remain incomplete and require live client verification.

Volitans and Mossback reject poison before effects are applied, including external applications, matching their released canBeAffected overrides. Other effects retain vanilla admission rules. The [splash-potion scenario](../tests/scenarios/p2-effect-veto.txt) verified that both creatures received Slowness and rejected Poison. The control villager received both effects.

Successful feeding, breeding and autonomous hunting consumption emit the food's item particles with the released hunt-and-eat burst geometry (12 particles, bounding-box-relative spread, speed 0.08). The [feeding scenario](../tests/scenarios/p2-saints-dragons-eating-particles.txt) exercises the stock-client path; visual verification remains pending.

Mossback throws use the native player eye height and the release's 0.25-block downward offset. The existing accepted-damage hook emits toxin after a successful hit rather than on a rejected hit. The Crucible reads the release's thermal capacities and processing costs from the merged datapacks and refreshes them after reload; invalid or missing definitions fall back to the released defaults. The screen gauge uses the same capacities. Existing jobs retain the saved cost and minimum charge; reserved-fuel and mid-job reload parity still require work.

Mossback now captures into a stackable throwable item with its baby bit, lands with the released 200-tick poison/nausea/blindness area effect and landing/toxin sounds, emits toxin on hurt, ignores fall damage, and breeds from pufferfish into juveniles with 1 HP that mature at 10 HP. Babies die on thrown landing without the adult loot. Float, panic, breeding, wandering and looking use mod goals; baby and thrown/landed animation clips are staged. Remaining limits: exact accepted-hit timing (pre-hurt hook only), XP/stat tracking, vanilla navigation sampling, exact eye position, custom particle and held-item renderers. [Mossback scenario](../tests/scenarios/p2-mossback.txt) (pending coordinator run).

The Crucible implements the released fuel tiers, nine-slot recipe matching, processing times, and pending output persisted with the block. The 14 upstream processing definitions are present. The Crucible also reads ordinary smelting recipes from the merged datapacks. The companion draws the released GUI atlas, coordinates, charge gauge, progress strips and start button using a generic [pack inventory screen](COMPANION.md#pack-inventory-screens-version-1). Its native menu retains grid locks, shift-click fuel routing and identity-bound reach checks. The 0.9.88 Java block uses one full-cube collision block with a tall visual model, not a two-block placement. Facing follows the placer. Unsided hopper/dropper input and block-hopper extraction now follow the release container slot order and synchronize with the live menu. The [automation scenario](../tests/scenarios/p2-crucible-automation.txt) passed with a block hopper above and below the Crucible. The lit state follows active processing while preserving facing and menu identity, with open/close transition sounds. Hopper minecarts use the same native bottom-face item-output callback as block hoppers (host regression added; live automation scenario pending). Mod-to-mod container access, block animation and the processing loop sound remain. [Native-menu scenario](../tests/scenarios/p2ax-saints-dragons-crucible.txt) (pending coordinator run; client visual check pending).

Cindervane's released brain includes retaliation and pack/maternal targeting, water escape, idle look, hunger hunting, movement intent and ground navigation, ground/air pursuit and combat, water chase, breeding, pack and parent following, drinking, autonomous flight and wandering (plus owned-dragon follow/rescue). Ground social behavior now assigns persistent parent and pack UUIDs, uses male leader ranking and four-member packs, suppresses juvenile combat, and lets mothers defend assigned babies. Drinking uses dry stances beside source water, the 15-tick alignment and 80-tick released animation with its cooldown. The [wild AI scenario](../tests/scenarios/p2az-saints-dragons-cindervane-wild.txt) checks assignment NBT. The drinking goal probes up to twelve native ground routes and skips unreachable banks. The release's exact path node limit, endpoint safety checks, tactical flight, async swim navigation and water breach transition, air-supply restoration, raid context and aggression configuration remain pending. Hunger hunting is also implemented.

Cindervane wild pack followers join an airborne leader and return to the ground when it lands. Formation slots have the released wing/rear spacing, smoothed leader heading and velocity, a four-tick plan refresh, correction deadband, forward-speed floor and separation. The flight route planner supplies waypoints while local collision checks and avoidance guard immediate carrier motion; slot leases approximate cleanup, and the existing raw cruise speed determines the speed scale. The [pack flight scenario](../tests/scenarios/p2-pack-flight.txt) exercises takeoff and landing (pending coordinator run).

The shared goal, look and combat caches expire inactive entity state using
server ticks. The AI unit test checks that a sweep removes departed mobs and
keeps recent goals. The [Cindervane scenario](../tests/scenarios/p2-cindervane-state-expiry.txt)
exercises the lifecycle addressed by [audit #109](https://github.com/devmogged/moddedMC-rust/issues/109).

Raevyx combat follows the released ability timelines and range/cooldown rules where the host permits. Chain, beam and roar use attributed registered damage sources; gore and rend use the released armor and toughness formulas. Beam visibility uses collider rays. Storm starts supercharge at tick 60 on ground or 47 in the air, sets thunder at tick 125 or 110 respectively, and gives 1200 ticks of double damage and health with a 4800-tick cooldown. The operator command `saintsdragons storm x y z` remains available for testing. The [combat scenario](../tests/scenarios/p2c-raevyx-combat.txt) exercises fall/lightning immunity, retaliation, chain damage, storm charge and cooldown. The storm preserves the greater of the remaining active rain and thunder timers and 1200 ticks independently, and tracks natural thunder in save-global data for wild-spawn eligibility. Remaining gaps: exact beam origin and shield-blocking source, transient beam redstone power, owner attack/raid/prey and parental targeting, exact aerial tactical movement, exact rider control behavior and remaining lightning renderer details. The dive-exit award uses observed downward rider motion instead of the original dive input. These behaviors need live verification.

Raevyx AI beam now resamples the server-side mouth anchor after updating aim, as in 0.9.88 `Raevyx.java:1039-1061`. Shot alignment, collision clipping, damage, wire power and effects share the refreshed origin. The animated client bone remains a separate visual parity gap; coordinator verification is pending.

Raevyx autonomous flight uses the 0.9.88 clear/thunder decision intervals (25/2 ticks plus jitter), takeoff rolls (1/80 and 1/4), keep-flying rolls (199/200 and 2999/3000), landing cooldown (100/0 ticks), cruise ranges (50–130 blocks, local alternatives 6–24), 8-block retarget radius, 300-tick target age, and the 34-degree dive with a 10-block pullout. Touchdown retains the release's downward motion so native collision establishes ground contact, without a separate support probe. The [autonomous flight scenario](../tests/scenarios/p2-raevyx-autonomous-flight.txt) verified clearance, native ground contact and thunder takeoff; the combat scenario also passed without the probe. The carrier body uses bounded flight route waypoints and conservative immediate swept block checks; exact parent assignment, ground-path failure history and full takeoff/landing transitions remain unavailable. Rain-only profiles and clear-weather dives now use the raw weather flags.

Atroxiia selects Slam, Swipe, Devastating Sweep, Helheim Quake, Gungnir Stab,
Precise Strike and underwater bite using released pacing and damage values.
Frost Impact applies slowness and weakness, requests the released native freeze
counter (140 + twice the stun duration, preserving a larger existing counter),
and suppresses Cindervane fire body. Helheim Quake freezes nearby exposed source
water and reserves a 100-tick Gungnir follow-up for the same fully frozen target,
bypassing the major cooldown while observing cadence and Gungnir's own cooldown.
Block raycasts gate ground and underwater attack selection; eye heights and
body collision remain approximations. Frost Impact checks native freeze eligibility
and the host now preserves counters above 140 ticks, allowing sustained freezing
and the quake-to-Gungnir reservation on ordinary ground. Global alliances
are implemented via [allies.rs](../mods/saints-dragons/src/allies.rs); rider-only Slither is implemented in [combat_atroxiia.rs](../mods/saints-dragons/src/combat_atroxiia.rs).
The [combat scenario](../tests/scenarios/p2c-atroxiia-combat.txt) exercises
close-range retaliation, sweep damage, obstructed attack selection and native
freeze application. The follow-up decision rules are unit tested.

Mounted Atroxiia routes attack to Slam/Swipe (X toggles) or underwater Bite,
R to Devastating Sweep, H to Helheim Quake (release before tick 22 cancels the
second impact unless pressed again), and G tap/hold to Gungnir Stab/Precise
Strike. Forward double-tap starts Slither with the released movement phases,
contact damage and per-target hit interval. Flex locks movement for 67 ticks.
Ground and swim rider movement use the released speeds, blended yaw, and vertical thrust. Rider ability cooldowns follow the release ability classes rather than AI
pacing. Built-in attack and double-tap callbacks use the shared mouse input integration; companion live testing, exact
sub-tick dual input timing, moving sounds and custom effects remain pending.
[Rider scenario](../tests/scenarios/p2c-atroxiia-rider.txt).

Ignivorus ground combat implements bite, body slam, wing swipe, stomp, fire breath,
magma-pillar roar, charged fireball, Skyfall and a partial leap, including melee
hunger scaling and saved combat state. [Combat scenario](../tests/scenarios/p2c-ignivorus-combat.txt)
covers fire immunity and retaliation; awaiting coordinator execution. Remaining
work includes exact score inputs and targeting, autonomous airborne combat,
bulldoze terrain carving, precise leap and breath sweeps, and terrain effects
(griefing-aware breaking and ignition, cooking acceleration, associated advancement).
Roar now spawns nine independent magma effects at ticks 10, 16 and 22, with
Java's stage-scaled rectangular impact volume, per-target UUID hit history, 5-tick
warmup, 34-tick lifetime, 9-tick subside, attributed damage, fire and horizontal
push. Stegonaut's amethyst effects also tick independently of the caster, with
the released 4/26/10 timing. Both are non-interactable world effects with
released model clips (see below). The host still needs a tickable saved
nonliving custom entity and companion animation sync for exact model and chunk
persistence; native team/pet ownership queries are used by [pillars.rs](../mods/saints-dragons/src/pillars.rs).
Dragonlord sword R now uses these same world-ticked effects: selected main-hand
stack, living non-spectator caster, horizontal look threshold, and a native
50-tick item cooldown. Three pillars spawn at 3/9/15 blocks on the
motion-blocking-no-leaves heightmap, with 18/22/26 damage and 0.9/1.1/1.3
knockback, player attack attribution, and native pet/team exclusion.
[Sword scenario](../tests/scenarios/p2-dragonlord-sword-r.txt) covers the
main-hand requirement, all three hits and cooldown (pending coordinator run).
Both pillar types use the native attackable predicate. The release's default
config values are used; configurable overrides, unloaded-column height lookup,
and persistent visual entities remain.
[Pillar scenario](../tests/scenarios/p2-magma-pillars.txt)
checks a victim entering after the roar's first wave spawns and expiration
(pending coordinator run).
The companion now renders both released pillar geometries, textures and
emerge/subside animation clips on transient item displays; their damage timing
is unchanged. The [VFX display scenario](../tests/scenarios/p2-vfx-displays.txt)
checks the magma clip transition and cleanup. A real client must verify both
models, orientation, the amethyst scale, and animation playback.
Charged fireball spawns an owned, mod-controlled fireball after the release windup.
The host sweeps the requested movement against native collider blocks and filtered
living entities; vanilla projectile movement and impacts are disabled for this
carrier. The charge-scaled explosion retains the projectile as direct damage
source and the dragon as causing entity. Volitans uses the same controlled
movement for its owned snowball carrier, with release gravity, drag, lifetime,
mob-attack attribution and poison area impact. Abandoned carriers expire after
three ticks rather than reverting to native impacts. Exact custom dimensions,
flight persistence, terrain effects and visuals remain partial.
Volitans has hunger-scaled melee, medium-specific AI selection, persisted cooldowns and breath energy, swept breath/orb damage, poison and roar stun, and water extinguishing fire/solidifying lava with Fire Hydrant credit for its owner. Externally applied poison is vetoed before admission (with existing poison cleanup) by the registered effect hook in [lib.rs](../mods/saints-dragons/src/lib.rs). Exact burrow collision, incoming attacker-specific reactions and full targeting/navigation remain pending. Breath and spines still use transient simulated trajectories. [Combat scenario](../tests/scenarios/p2c-volitans-combat.txt) covers melee damage, a live orb carrier, orb impact poison and poison removal (pending coordinator run). The [projectile hooks scenario](../tests/scenarios/p2-projectile-hooks.txt) checks the excess freeze counter.

Stegonaut AI combat selects bite or chin slam with the released 26-tick cadence,
individual cooldowns, tick-13 impact, hunger scaling and knockback. Chin slam
uses the new attributed mob-attack call for (8 + 4) times hunger scaling.
Its tame aura refreshes Resistance I and Absorption I on its owner, same-owner
dragons and native pets, and native allied players. It explicitly removes both when a target leaves or the source dies,
unloads or is captured. [Combat scenario](../tests/scenarios/p2c-stegonaut-combat.txt)
checks chin-slam retaliation and aura removal with long-duration effects (pending
coordinator run). Bound Stegonaut binders anywhere in the player's main inventory,
armor or offhand refresh portable Resistance I and Absorption I on the holder,
nearby players and owned mod dragons/native pets every 20 ticks, with dimension-wide target
cleanup when the source is removed. [Portable aura scenario](../tests/scenarios/p2-stegonaut-portable-aura.txt)
checks empty binders, main inventory, offhand and explicit cleanup (pending coordinator
run). Mounted Stegonaut supports X melee selection, rider-directed melee, G charge/release, H tap/hold/repress, Ctrl+4 flex, ground jumping and acceleration. Ground eating cancels before 29 ticks, fires 18 ticks after a full-charge release and cools down for 30 ticks. Ground slam hits at tick 18, chains at tick 23 and hits again after 25 ticks, spawning sixteen independent pillars with a four-tick warmup and 26-tick active lifetime. The [combat scenario](../tests/scenarios/p2c-stegonaut-combat.txt) also checks mounting and documents manual companion input tests. The selected melee uses the vanilla attack key through the mounted input callback. Remaining: original chunk renderer, exact collision and screen shake,
separate particle/icon visibility;
raid membership, exact visibility, last attack and
projectile damager history. The hurt callback exposes source entities, but the mod does not yet use them for this behavior
or transform incoming damage for 30% fall damage and wild Stegonaut immunity; a player
attack callback is needed for the pre-damage baby-hit advancement.

Issue #196: Mounted Stegonaut bite and chin slam now admit attackable non-allied living targets even if the autonomous prey filter excludes them (including non-allied Ivy); allied targets and village defenders remain protected. The released abilities use the forward sweep filter for mounted attacks and the direct AI target check otherwise (`StegonautBiteAbility.java:77-94`, `StegonautChinSlamAbility.java:80-100`, `DragonMeleeGeometry.java:121-147`, `DragonEntity.java:2425-2429`). Unit regression coverage; CI pending.

The appended pet/seat ABI exposes native ownership and scoreboard alliances.
Dragonlord landing shockwave and sword abilities share the same living-target
filter, protecting owned native pets, tame dragons and native allies; Cindervane
combat and fire-body aura also recognize native allies and same-owner pets.
All eight dragon mounts now supply their released neutral rider anchors, with
separate Cindervane owner/guest and slash-grab offsets. Dismounts search the
species-specific candidate offsets using native floor and clearance validation.
Ground dismounts approximate passenger width and hand preference; the engine
falls back to its normal safe dismount search. Global ally lists and animated client seats also apply. [Pet and seat scenario](../tests/scenarios/p2-pets-seats.txt)
covers portable pet buffs and mount/dismount lifecycle (pending coordinator run).

The released `DragonRiderSeat.positionAnimatedRider` uses a neutral yaw-relative
server attachment for ordinary riders and samples the actual animated bone
locator on the client. All eight neutral offsets are already ported; Cindervane's
slash-grab fallback now restores the ordinary seat when mounting fails or the
held passenger leaves. The companion now supports generic animated seats:
rig metadata identifies the bone and model-pixel offset, the body display
identifies its carrier, and sampled offsets follow the carrier's current yaw.
All eight dragons have their released locator bones and offsets, including
Cindervane's two seats, Nulljaw's hanging height and the ground dragons'
two-tick freshness limit. Cindervane's mounted slash grab uses the controlling
owner's reported `automountBoneRight` world position and the released neutral
anchor when a sample is missing or stale. The host additionally validates
visibility, reporter identity, finite coordinates and distance; the grab itself
clamps the offset to eight blocks. The [slash-grab scenario](../tests/scenarios/p2-slash-grab.txt)
exercises the companion report with a headless rider. The
[mount scenario](../tests/scenarios/p2-mount.txt) records manual companion
acceptance checks; the bot verifies the logical riding lifecycle only.
Fixed body displays now prepare the seat at the current render time for the rider and
camera. The visual transform uses the release's unscaled seat offsets and full
bone rotation. Cached seat and locator offsets use the renderer's position history
for both capture and reprojection, matching `DragonRiderAttachments.java:135-139`
in 0.9.88, including remote entity interpolation. Real-client verification remains
pending. The controlling rider's sneak key maps to descent during dry
flight on Cindervane, Ignivorus, Raevyx and Volitans. Dry ground takeoff needs a
new ascend press, and an already-held ascend can still breach water.
The headless mount scenario passed 25 riding assertions across all eight
species, including Cindervane guest seating and owner reclaim. The Cindervane
flight scenario verified restart persistence and landing. It also measured the
dragon at Y=100 after the ceiling cleared with ascend held, then observed
takeoff and airborne descent metadata after a fresh press.
[Mount scenario](../tests/scenarios/p2-mount.txt) ?
[Cindervane flight scenario](../tests/scenarios/p2a-cindervane-riding.txt)

The scenarios used implementation `28bc4e990`, Pumpkin `b508a0a4e1` and
an `.mmc` with SHA-256
`4ecca3a989a0a18a6cfb391315454e767750381f27c639e65c93334a44e4f726`.
Local logs are in `run/codex-riderseat-mount-track` and
`run/codex-riderseat-takeoff-height`. Real-client checks for camera alignment,
first-frame seat placement and airborne input remain in the scenario checklists.

Varasuchus AI uses the released half-health phase threshold, 21/33-tick
phase transition, 30-tick attack cadence and 14-hit slash barrage. Its
phase persists in NBT and AI melee scales with hunger. Owner retaliation,
nearby wild baby defense and prey targeting are implemented in part.
Horn gore compensates for three or five armor points according to phase and
uses the live attack, armor, toughness and knockback resistance attributes.
Varasuchus has a base attack attribute of 10; bite, gore and claw scale from
the live attribute, and hunger scales ability damage without rewriting it.
Mounted slash barrage excludes village defenders as well as trusted allies from
its sweep and impact checks (`VarasuchusSlashBarrageAbility.java:121-142`,
`DragonEntity.java:2425-2429`; issue #196; CI pending).
Tail sweep compensates for all armor reduction. On land, attack startup
requires an unobstructed collider ray; the eye positions approximate the
release's pose-specific eye heights using collision bounds. Claw terrain destruction, raid and roost defense, and exact
vision and mother assignment remain pending. The juvenile advancement currently
follows successful hits.
[Varasuchus combat scenario](../tests/scenarios/p2c-varasuchus-combat.txt)

Nulljaw's attack run uses the released orbit, staging, dive and egress phases,
with staggered pincers for groups of three or four. Its bite has the 5/2/10 tick
track, 12-tick recovery cooldown and 8 base damage scaled by hunger. Wild
retaliation alerts squads of up to four, and adults hunt visible shulkers.
Tamed adults scan within 32 blocks of their owner, require a Shulker shooter
and intercept its bullets when the shooter targets the owner or the bullet
approaches the owner's body center within eight blocks. Tracked bullets remain
valid within 40 blocks of a living owner. Saved cloak state counts loaded ticks
and removes invisibility from the dragon and recorded rider on expiry, dismount
or death. An adult owner can mount without a saddle above 30 happiness.
Secondary (H) presses toggle the saved five-minute cloak for the rider and
dragon. Primary (R) presses sample the mounted collision shell every half block
along the rider's look direction, stop at the first obstruction, and teleport to
the last safe point 1–16 blocks away with a 40-tick cooldown. The mounted bite
reuses the AI bite timeline, sound and damage, using the released body-facing
sweep rather than a single AI target. The rider attack uses the vanilla attack mapping.
For issue #196, an authorized rider of an untamed adult Nulljaw can now use
bite as well as teleport; cloak remains owner-only. Java: `Nulljaw.java:1352-1370,1468-1472`,
`RideableDragonBase.java:509-534`. Regression coverage checks the rider ability
dispatch; live verification remains pending.
Exact effect-presence checks, independent effect icons,
direct damage source immunity, teleport world-border/entity collision and custom
tracking packet, and strict-air navigation remain pending. The bot scenario
checks mounting and saved cloak cleanup; actual companion actions need a live
client, with manual checks listed in the scenario.
[Scenario](../tests/scenarios/p2c-nulljaw-combat.txt).


All eight adult dragons have the released ambient interval and weighted grumble
profiles and their own feeding sound, including juvenile feeding pitches.
Dragon hurt, feeding, Cindervane attacks and grumbles use the entity-bound
one-shot packet when supported; death sounds remain positional. Moop uses the
vanilla generic hurt and death sound inherited from its Java superclass.
The movement sound table follows the released animation keyframes rounded to
20 Hz and uses the current server-selected clip. Flight cues use the available
ground-contact and takeoff state. The exact playback rate, phase and blended
GeckoLib animation controllers need a client animation keyframe callback or
a synchronized animation clock. Timed or looping moving sounds need a generic
start/update/stop sound-instance interface with an entity emitter, duration,
loop flag and gain/pitch updates; vanilla entity-bound one-shots alone cannot
provide that. Suppressing unrelated native carrier sounds needs a generic
per-entity sound suppression operation. Ability-specific cues also depend on
the corresponding ability state machine. The packet scenario covers Stegonaut
feeding and ambient sounds and Moop hurt/death; real-client synchronization
and flight acoustics still need manual verification.
[Audio scenario](../tests/scenarios/p2c-audio.txt)

The Ignivorus Egg advances through three crack stages while on the Ignivorus
Incubator. Progress persists across restarts. The hatchling starts with 90 health,
uses the original juvenile rig in the companion, and grows over 24,000 loaded
mob ticks. The test seeds progress near stage boundaries. Hatching awards the
released `hatch_ignivorus` advancement. All four Ignivorus roost templates in the
0.9.88 JAR contain no Ignivorus egg or chest; the top-left template contains the
incubator and an adult dragon. The released egg sources are breeding and Ivy's
trade table, not a generated roost egg.

Feeding a juvenile down to age zero now completes maturation during the
interaction, including its adult attributes, pending appearance, heart particles
and owner Codex refresh. Raw moop resets the remaining age to 24,000 ticks
and freezes it, as in `DragonEntity.setGrowthStunted`. Ignivorus restores
its configured bite damage and Nulljaw restores its configured adult health
and armor. The age-boundary and stunting regression is in `eggs.rs`;
in-game validation of this change is pending.

Stegonaut, Varasuchus, and Atroxiia eggs use the same saved progression with
their released 30,000, 24,000, and 24,000 tick timers and respective starting
health of 50, 80, and 30. The original juvenile rigs are included in the asset
build. Varasuchus hatched in the End matures into the Void-Kissed variant.

The Volitans Egg requires waterlogging for its 18,000-tick incubation. It
preserves progress while dry, retains water when it hatches, and produces a
juvenile with 60 starting health.

A Cindervane clutch can hold up to three eggs, advances through three
crack stages in 12,000 loaded ticks, and produces one 40-health hatchling
per egg. The original clutch and juvenile models are included. Piebald appearance is rolled at hatch and applied at maturity. Trampling is implemented in [eggs.rs](../mods/saints-dragons/src/eggs.rs).

The Raevyx Egg incubates in 18,000 ticks normally and at the 9,600-tick
rate during thunder. Lightning within the release's three-block expanded
collision box hatches it immediately. The server scenario verified thunder
and summoned lightning. All seven egg blocks report the hatch stage (0 to 2)
to comparators. The Volitans scenario covers adjacent comparators and comparators
reading through a solid block. Trampling and hatch advancements are implemented in [eggs.rs](../mods/saints-dragons/src/eggs.rs).

Incubation advances one actual block crack stage on a progress threshold, then
checks for completion, including shortened hatch durations. Each successfully
hatched dragon emits the released native `entity_place` game event; owner
Codex records are written only after the egg is successfully replaced.
The threshold regression and consistent stage/progress scenario fixtures cover
the implementation; the scenarios have not yet been rerun.

The Arrow of Venom uses the released recipe and item model. Bows and crossbows
launch it at 1.35 times normal speed with no water drag. A damaging hit clears
the target's hurt cooldown and applies Poison II for 30 seconds and Blindness
for 5 seconds. The server scenario checks water motion, both weapons, and
picking up the spent arrow after a restart. The flight and impact renderer
remains part of the projectile parity work. Ivy's incoming friendly hits and combat targeting now use her own owner-trust, village-defender and native-alliance rules instead of the dragon kin rule (IvyTheDragonMerchant.java:1560-1585,1895-1916). Wild Cindervanes are not automatically friendly to wild Ivy. Native projectile hit ordering remains to verify. Volitans rejects poison via the effect veto; exact projectile-specific immunity remains to check.
[Arrow of Venom scenario](../tests/scenarios/p2z-saints-dragons-venom-arrow.txt)

Ivy's timed melee and venom attacks retain the target selected at attack start.
An invalid or out-of-range melee impact cancels subsequent combo hits and the
jab-cross retreat. The jab-cross retreat occurs at tick 15 in either stance.
The committed-target regression test and runtime scenario still need execution.

The eight binders capture an owned dragon and release it with the same UUID,
health, name, and saved mod state. The stock-client ground checks cover all
eight species, blocked release, wild capture denial, and a restart with a
filled binder. Raevyx, Cindervane, Ignivorus, and Volitans also have a five-block
air release, also verified with a stock-protocol client. They descend using
the port's shared flight goal. Capture requires the dragon to be free of
passengers and vehicles. The original tamed flight AI and Codex tracking when a binder is destroyed remain pending. Pocket Dragon is awarded in [binders.rs](../mods/saints-dragons/src/binders.rs).
Binder capture also preserves owner and styled custom-name metadata; host restoration already resets motion and fall distance and checks collision. Controller and Creative-tool hints, grooming tool stack limits, fixed potion drink particles, and Dragonheart ability hints follow the released item behavior. The stock-client implementation still lacks the katana's critical-hit bonus and exact client-side targeting/rendering.
[Binder scenario](../tests/scenarios/p2aa-saints-dragons-binders.txt)

The three swarm spawn eggs use the released creature identities and starting
health of 12, 6, and 16. The group egg spawns all three in order along the
x-axis at two-block intervals and consumes one item in survival. The
companion pack includes all three original rigs and animation sets. A stock
client receives display fallbacks. The scenario verified the four eggs,
persistence, spawning without gravity, and original hurt and death audio.
Suspended wandering uses the released movement speeds and takes clear, straight
routes. The weighted route planner in [flight_route.rs](../mods/saints-dragons/src/flight_route.rs) now paths around obstacles; the encounter's spawn and death animations and exact native hitboxes remain pending. The stock
`/saintsdragons items` packet includes all eight binders and all four swarm
eggs. In a local 24-creature smoke check, the final tick query read 4.72 ms
with ground movement and 3.94 ms with suspended wandering on the same engine
build. This is a short run with different world seeds and an engine test build
in the background.
[Swarm spawn egg scenario](../tests/scenarios/p2ab-saints-dragons-swarm-eggs.txt)

Swarm members now use explicit target and combat goals: retaliation takes
priority, followed by players and other living entities; swarm members and
Endermen are excluded. Latcher bites, Winged pulls and dives after two successful
pulls, and Whettled claws or charges with their released damage and attack
timings. Reservations limit attacks on one target and the nucleus bounds
targeting. The route planner uses the released weighted Lazy Theta* search,
with continuous swept body clearance and Pellucida exclusion for all three
swarm species. Native carrier motion still approximates the original collision
geometry.
The full Draconian armor set pacifies swarm members
unless the wearer is their last attacker. Target selection and attacks read
the four worn item IDs through the generic equipment interface.
[Swarm combat scenario](../tests/scenarios/p2aw-saints-dragons-swarm-combat.txt)

A player-placed Draconian Nucleus records its owner. The Controller toggles
owned encounters within 64 blocks, removes the active swarm when it stops an
encounter, and observes the 1,200-tick reactivation delay. An unowned Nucleus
activates for a nearby survival player. The server scenario verified all three
waves (6, 9 and 12 creatures), non-owner denial, persistence, both Controller
use paths, and the summon cue. The wave bar and battle music now signal living
players in the 64-block inflated box every 20 ticks, with the released progress,
music start delay and expiry. Native boss bars replace the released custom
overlay art; the companion loops and fades the keyed track. Block display clip
metadata selects idle/spawn; the local pack stages the animation from the
released Java source when present. Wave spawn and reactivation deadlines now
use persisted world game time, the first-wave effects start after 200 ticks,
and the registered adult collision box (including nearby entities and the
world border) determines spawn clearance. Existing saved countdowns migrate
on the first loaded tick. Source combat and coordinator verification remain.
Advancement awards are implemented in [nucleus.rs](../mods/saints-dragons/src/nucleus.rs); species combat is in [swarm.rs](../mods/saints-dragons/src/swarm.rs). Controller summons keep an empty death loot
table after restart. The live scenario killed a reloaded summon and found no
item drops, then confirmed that a naturally summoned Latcher retained its
released loot table.
[Nucleus and Controller scenario](../tests/scenarios/p2ac-saints-dragons-nucleus.txt)
[Nucleus wave bar and music scenario](../tests/scenarios/p2-nucleus-wave.txt)

The original Nucleus template and its jigsaw placement generate in End Barrens.
On a fresh seeded world, the scenario located the structure, read the original
dormant NBT, and confirmed a nearby survival player heard the summon cue and
started the first wave.
[Nucleus world generation scenario](../tests/scenarios/p2af-saints-dragons-nucleus-worldgen.txt)

Deepslate Worldroot Ore generates below ground in the Overworld. Dragonheart Ore
generates on the underside of End islands in Barrens, Midlands, and Highlands.
The port uses the release's feature definitions in the 26.3 registry directories
and biome modifiers for the release's Fabric feature registrations. The seeded
scenario found nine Worldroot blocks and two Dragonheart blocks in newly
generated chunks.
[Ore world generation scenario](../tests/scenarios/p2ag-saints-dragons-ore-worldgen.txt)

Adult spawn eggs save gender and roll the released skin weights. Cindervane and
Volitans each have a 15% chance of their alternate skin, Raevyx 10%, and
Ignivorus 5%. A Varasuchus spawn egg selects Void-Kissed in the End. The live
scenario verified the Overworld and End variants and retained the End
Varasuchus's appearance through a restart.
[Spawn egg appearance scenario](../tests/scenarios/p2ah-saints-dragons-spawn-appearance.txt)

The original Ignivorus and Varasuchus roosts and Ivy's house generate with their
released jigsaw placement and biome rules. The seeded scenario located all
three, verified that Ivy spawned and her chest retained its original loot table,
and checked the template dragons' health, skin and gender. Varasuchus retained
its persistence flag after a server restart. A template dragon keeps its spawn
block as home and finds the template's sleep anchor marker. At night it returns to
the anchor, settles and plays its fall asleep and sleep clips, and at day it wakes
and keeps to its territory. The Ivy house template's legacy grass and chain
palette entries are renamed to short grass and iron chain at pack time.
[Roost and house scenario](../tests/scenarios/p2ai-saints-dragons-roosts.txt)

The Java block and item registries have no additional legacy decoration IDs.
Ivy's house uses vanilla decoration NBT: pack staging now upgrades seven
banners (29 layers), seven player head profiles, nine bookshelves (30 books)
and the invisible frame's Armaralis Egg player head, preserving its texture,
name and -20% mainhand movement speed modifier. The five paintings retain
their released variant data. The egg retains its yellow non-italic styling;
structure placement still needs to rotate painting facing along with position.
[Legacy decoration scenario](../tests/scenarios/p2-legacy-decor.txt) (pending coordinator run).

Cindervane, Atroxiia, Nulljaw, Moop and Mossback join the biome spawn pools of
their released biome tags with the 0.9.88 config weights and group sizes. The
natural spawner and chunk generation pick from vanilla and dragon entries by
weight. Each species keeps its `canSpawnHere` rule: dry, open ground, a
competing vanilla creature weight of at least five and no snowy slopes for
Cindervane, End Barrens for Nulljaw, the animal-spawnable block tag and raw
brightness above eight for Mossback, and the `DragonSpawnRules` density limits
outside chunk generation. A wild adult rolls the released gender and skin
weights. The rule runs on its first AI tick, not at spawn. The scenario found
a generated Cindervane in the jagged peaks and checked its appearance.
[Natural spawn scenario](../tests/scenarios/p2aj-saints-dragons-natural-spawns.txt)

Raevyx, Stegonaut and Volitans use the release's custom spawners with the
0.9.88 config defaults. Every few seconds each one may pick a player standing
in its biomes and search around them: Raevyx on open, dry ground under the sky
while it thunders, Stegonaut on covered ground in lush caves at least 24 blocks
from players, and Volitans on the floor of a water column at least three blocks
deep. A spawn needs room for the species' hitbox and passes the density limits.
It also skips players with a wild one of that species nearby and regions it
already filled. Raevyx comes in packs of one or two and Stegonaut of one to
four. Wild dragons don't despawn far from players, as with Java's tamable
animals, and Volitans breathes underwater. The scenario builds each habitat and
checks the rolled appearance of each spawn.
[Custom spawner scenario](../tests/scenarios/p2ak-saints-dragons-custom-spawners.txt)

Both natural and custom spawners clamp configured integer weights to 0–5000
and group sizes to 1–10 before reducing the minimum to the maximum if needed.
A zero or negative weight disables spawning. Java:
`SaintsDragonsConfig.java:159-213`, `FabricClothConfigHelper.java:392-400`,
`RaevyxStormSpawner.java:133-142`. Regression tests cover the bounds;
runtime verification remains pending (issue #201).

All fourteen adult registrations specify the released health, movement speed,
armor, follow range, knockback resistance and declared attack values, including
flying speed where declared. Carrier attack values absent in the Java attribute
supplier are neutralized to zero. Density checks use uncapped box queries; the
custom spawners use dimension build bounds and test individual block collision
boxes. Ground pool entries use the custom mob?s default terrain placement.
Nulljaw uses native monster darkness and difficulty; Moop still gets the
surface-water predicate through its cod carrier. The custom spawners use the
registered body for native entity and border clearance, then spawn the first
pack member with `NATURAL` and the others with `EVENT`. Attribute presence and
post-initialization spawn clearance need review.
Raevyx wild spawns now reject summoned-only thunder using the saved natural-thunder countdown. The following scenario covers representative
adult attributes and the hatch advancement.
[Spawn and attribute scenario](../tests/scenarios/p2c-spawns.txt)

A player who moves on a Cindervane or Raevyx egg without sneaking breaks it one
time in ten with the turtle egg break sound, as `stepOn` does in 0.9.88. A
Cindervane clutch loses one egg at a time. A player standing still doesn't
trample, since vanilla calls `stepOn` only from movement.
[Egg trampling scenario](../tests/scenarios/p2al-saints-dragons-egg-trampling.txt)

Ivy's `open_trade` dialogue nodes open the vanilla trading screen. The first
time, she rolls the released `ivy_trades` table: the fixed Hearty Dragon Meal
trade and four of the six weighted dragon egg trades, with their counts,
result pools and enchantments. Her villager carrier then counts uses and saves
the offers. Trades give no experience, as in 0.9.88. The villager's yes and no
sounds still play.
[Ivy trading scenario](../tests/scenarios/p2am-saints-dragons-ivy-trades.txt)

Additional or replacement trade files in any datapack namespace are loaded on
the next merchant open after a reload. The configured restock interval also
refreshes offers on open; an already-open screen cannot be replaced through
the current host call.
[Ivy trade reload scenario](../tests/scenarios/p2-ivy-trade-reload.txt) (not yet run).

Closing Ivy's trade screen resumes the selected dialogue node three ticks later,
for the matching player and merchant, as in the release.
[Merchant close scenario](../tests/scenarios/p2-ivy-merchant-close.txt)

Atroxiia, Ignivorus, Raevyx and Volitans are tamed as in 0.9.88: food does
nothing until the dragon is weakened to its stun health (100 HP for Ignivorus,
60 for the others). A hit that would take it lower leaves it at that health and
holds it for 30 seconds. While held, it takes no target and doesn't move. Feeding
it then rolls the species' chance for that food. A failure heals it back to full
over a few seconds, and an unfed dragon recovers when the hold runs out. A
tamed dragon sits, and food heals it. The scenario covers the weakening message,
the held health, failed and successful feeds, and the timeout.
[Stun taming scenario](../tests/scenarios/p2an-saints-dragons-stun-taming.txt)

Crouch-feeding a tame adult its species' food puts it in love for 30 seconds. A
tame female and male of the same species in love find each other within the
species' partner range. A sitting dragon gets up when it has a mate. The lower
Java UUID (signed high and low halves) coordinates the pair independently of
temporary entity IDs. The pair
court for three to five seconds, then lay their species' egg on the nearest open
ground between them. The egg belongs to the mother's owner and holds a random
baby gender. Both parents then wait 6,000 ticks before they can breed again. The
courtship goal waits a random 40–80 ticks after stopping before it can retry;
both reservations are released and both participants wait before pairing again.
This uses a shared reservation rather than Java's independently started brains.
Ground courtship uses the released 0.55 movement speed cap. Exact navigation
arrival, movement failure and aerial landing remain outstanding. The scenario
breeds two Raevyx, finds the egg and checks the cooldown message.
[Breeding scenario](../tests/scenarios/p2ao-saints-dragons-breeding.txt)

Volitans court only in water for at least 60 ticks and look for a solid
underwater floor within eight blocks horizontally and twelve down. Their egg
is waterlogged. Nulljaw eat chorus fruit and court for 60 ticks before giving
birth to a live juvenile with 70 health, 4 armor, a 0.55 hitbox scale, and the
owner of the parent that completes the goal, falling back to the mate?s owner.
Both parents can finish after their own 60 active courtship ticks. Breeding
sets both parents? 6,000-tick cooldown.
Successful breeding spawns 1â€“7 experience when mob loot is enabled and awards
the animals-bred statistic to the first available feeding player. The `bred_animals` trigger receives the live parents and the Nulljaw
juvenile. Egg-laying supplies only the parents.
[More breeding scenario](../tests/scenarios/p2at-saints-dragons-more-breeding.txt)

A wild adult Stegonaut is tamed by any of its foods. Clicking a wild adult
Varasuchus with an empty hand mounts it. It bucks in place for 90 ticks, then
rolls its 16.67 percent chance. On a success it accepts the rider and follows
them. On a failure it throws the rider off, turns on them unless they're in
Creative, and refuses another ride for five seconds.
[Wild taming scenario](../tests/scenarios/p2ap-saints-dragons-wild-taming.txt)

The server tracks the release's gameplay advancements, now in the 26.3 layout, and
shows them in their own tab. Criteria from vanilla triggers, such as picking
up a Draconic Codex or a dragon egg, fire on their own. The mod awards the
ones the release grants from code: clicking a dragon, meeting Ivy, taming each
species, hatching each egg (the owner, or players within 32 blocks), a Raevyx
egg hatched by lightning, binding a dragon, and summoning, meeting and
defeating the Draconian Swarm. `/advancement` and `advancements={...}`
selectors accept their ids.
[Advancements scenario](../tests/scenarios/p2aq-saints-dragons-advancements.txt)

All 84 released advancement files are now included, including the 32 previously
missing recipe-reward definitions. Folded Horizon retains the release's seven
binder recipe IDs and supplies the current Pumpkin predicate parser's `recipe`
alias, since it does not read `recipe_id`. The 13 custom Crucible recipes
already use the mod's own shaped and smelting implementation.
Pellucida uses the release's zero hardness, purple map color and slime sounds,
while its glass collision shape remains solid. Recipe rewards are supported by the integrated Pumpkin recipe hooks (engine pointer commits `2c128c8`, `321b49a`).
The released brewing criteria are awarded when the player takes the corresponding custom potion from the bottle slot, including shift-click; the engine matches vanilla potion IDs and the mod maps its custom output IDs. [Brewing regression scenario](../tests/scenarios/p2-brew-trigger.txt) checks both custom outputs and excludes ordinary potions and brew completion. Pellucida
is ignored by mod-side swarm path clearance and by the native movement collision
query for the three registered swarm species. Ordinary entities retain the
solid shape. The host applies registered adult width, height and default eyes
independently of the carrier, and the eight dragon parents ignore native
push/knockback. Ignivorus has 26 nonphysical attack regions, sampled from the
locally staged released geometry and animation tracks. The host validates the
nearest ray intersection against server reach, terrain, and the border, and
applies the released region's damage multiplier through native player melee.
The companion uses server region snapshots for attacks outside the parent box;
right-click retains parent-body/ordinary block picking. Juveniles disable parts
and use the species' hitbox factor combined with the vanilla age scale.
The progression scenario checks a newly included inventory
criterion and an immediate survival break and drop of Pellucida.
[Progression scenario](../tests/scenarios/p2bb-saints-dragons-progression.txt)

[Pellucida collision scenario](../tests/scenarios/p2bc-saints-dragons-part-collision.txt)
checks that an ordinary falling item still lands on Pellucida. The native
swarm corridor scenario checks traversal (pending coordinator run). The mod unit test covers
swarm clearance through Pellucida and rejection of stone and unloaded cells.

Every dragon has 100 hunger saved with it. Hunger drops by one for each 4800
ticks, twice as fast while a player rides. At zero the dragon takes 2 starvation
damage every 80 ticks. Each meal adds 10, or 20 for a Hearty Dragon Meal, and
feeding a tamed dragon at full health with hunger to spare says "Feeding ...".
Below 60 hunger the Cindervane's bites and slashes weaken to a quarter of their
damage at 30. A tamed dragon loses 2 happiness every 9600 ticks, two or four
times as fast when hungry, gains 4 or 8 from meals and loses 2 when hit. At 60
happiness or less it slows, down to half speed at 30, and shows angry particles
when hurt.

Cindervane adult and juvenile taming share the released food-chance resolver:
the packaged profile supplies 25%, 33.3333% (chicken) and 50% (hearty meal).
If the chicken key is absent, chicken uses the mean of base and hearty only
when base is greater; otherwise it uses base. Missing base/hearty values fall
back to 4%/2% (Java: `CindervaneInteractionHandler.java:312-330`).

A wild juvenile tames from its species' food with the adult's chance
(Cindervane, Raevyx, Ignivorus, Volitans, Atroxiia and Varasuchus) or always
(Stegonaut). Feeding a tamed juvenile brings it 2400 ticks closer to adulthood,
or 4800 for a Hearty Dragon Meal. Its owner can feed it raw moop to keep it
small for good.
[Hunger and juvenile scenario](../tests/scenarios/p2ar-saints-dragons-hunger-babies.txt)

The eight hatchling/live-birth dragon rigs use their released geometry, animation
files and gender textures. The display changes item model and transform as the
dragon grows, rebuilding the Cindervane's extra display parts when needed. A
juvenile ignores adult skin variants, preserving its gender texture until maturity.
[Juvenile rig scenario](../tests/scenarios/p2-juvenile-rigs.txt)

The seven roster dragons now scale their carrier attack damage attribute with
the same hunger multiplier as Cindervane's abilities, restoring their base damage
at 60 hunger or higher. Ignivorus keeps its juvenile zero damage and adult
base of 50. Cindervane, Raevyx, Ignivorus, Varasuchus and Volitans acquire their
released prey types at 60 hunger or less. After a credited kill, they look
for fresh food drops (at most 100 ticks old) around the kill for 60 ticks and
eat one every 20 ticks, restoring 10 hunger. Species combat controllers now exist in `combat_*.rs`; dedicated aerial hunting landing and interaction animation blending remain pending. Food item particles are implemented in [particles.rs](../mods/saints-dragons/src/particles.rs).
[Hunting and melee scaling scenario](../tests/scenarios/p2ba-saints-dragons-hunting.txt)

A tamed adult Varasuchus heals 10 health from its ordinary food or 35 from a
Hearty Dragon Meal, which also grants Regeneration II for 200 ticks. Meals
restore hunger and share the species' feeding cooldown with growth and breeding.
A wild Varasuchus refuses ordinary interactions while falling asleep, sleeping,
or waking at its roost. Follow AI is also gated on the sleep state. The seven
released sleep-capable dragons now follow their owner's actual bed sleep at
night and wake when the owner wakes or conditions no longer permit sleep.
Wild sleep uses the released pressure thresholds, hunger/health adjustment,
accumulation and rest rates, and saves pressure in entity NBT. Volitans seeks
water ten blocks above its body using the released column search bounds; the
async swimming controller is approximated by collision-checked motion.
Repeated passive sounds from familiar sources attenuate sleep disturbance.
Owner bed sleep clears reentry suppression, as in the released
`DragonSleepComponent.handleTamedDragonSleep`. Cindervane cannot sleep while
breathing fire or using an ability; Volitans cannot sleep or seek a sleep depth
while using an ability; Varasuchus cannot sleep during phase two or an active
ability, including at its roost. Immediate wake clears a saved command snapshot
even after a restart has discarded the transient sleep state.
[Phase-two sleep scenario](../tests/scenarios/w1-sd-sleep-phase.txt) awaits
coordinator execution. Exact client transition timing, the released distinction
between command and seated pose, and full native roost containment remain.
Java saves the sleep command snapshot but resets sleep/transition/lock flags on
load; it does not immediately restore the command from that snapshot. Exact
restart behavior needs an upstream oracle.
The tamed mounting interaction wakes the dragon immediately and allows the
adult owner to ride without a saddle, subject to happiness. Varasuchus now
handles rider ground/swim movement, double-tap dash, flex, phase shift,
phase-dependent claw/tail sweep and barrage, and held tailguard. The final-hurt
hook cancels qualifying close-range damage and applies the parry sweep.
Melee mode is persisted and bite/horn attack uses the shared mounted vanilla attack callback ([rider_actions.rs](../mods/saints-dragons/src/rider_actions.rs)).
Claw terrain destruction follows the mob-griefing rule and the separate release
dragon griefing config switch; waterlogged block handling is not reproduced.
[Varasuchus rider scenario](../tests/scenarios/p2-rider-varasuchus.txt)
[Varasuchus care scenario](../tests/scenarios/p2au-saints-dragons-varasuchus-care.txt)

The released saddle carriers are Cindervane, Atroxiia and Stegonaut. Owners
install a saddle in the main hand, consuming it outside Creative, and the
saddle drops on death. Ignivorus, Raevyx, Varasuchus, Volitans and Nulljaw
mount without one. Juveniles and owners of dragons at 30 happiness or below
cannot mount; Cindervane alone permits a second player once its owner is
aboard. The owner can reclaim the first seat. Ground dragons no longer use
the existing Cindervane flight movement. The host supplies ordinary dismount
and carrier seating with species-specific dismount candidates; the companion
samples the animated rider offsets. Nulljaw's collision nudge remains pending. Per-species rider movement and abilities are implemented in the species combat controllers; exact physics and live checks remain.
[Mounting scenario](../tests/scenarios/p2-mount.txt) (pending coordinator run).

Nulljaw juveniles accept chorus fruit, with a one-in-five wild taming roll and
no wild feeding cooldown or hunger reward. Once tame, chorus fruit advances
growth by 2,400 ticks and adds 10 hunger; raw moop stunts growth for the owner.
Both tame feeding paths use a 24-tick cooldown. The Codex records hunger for
live and bound dragons, defaulting old records to full hunger.
[Nulljaw juvenile and Codex hunger scenario](../tests/scenarios/p2av-saints-dragons-nulljaw-juvenile.txt)

Grooming uses the five-minute scale regrowth cycle, with a ten-tick brush
cooldown. A tame juvenile may be brushed but cannot be plucked. An owner can
pluck three scales once per shedding cycle, costing five health and 40 happiness,
with the released status messages, hurt sound and hurt clip. A hit wakes a
roosting Ignivorus immediately or starts the Varasuchus wake-up animation; both
are prevented from falling back asleep for 600 ticks. Sensory disturbance
uses game events and bounded source familiarity; the single-clip display
cannot layer hurt over the sleep exit animation.
[Grooming and sleep scenario](../tests/scenarios/p2ay-saints-dragons-grooming-sleep.txt)

The [player movement scenario](../tests/scenarios/p2-dragonlord-moves.txt) checks the Dragonlord midair jump and Blood Tempest double-tap dodge. Movement uses the vanilla input packet (four server ticks approximate the 200 ms tap window); optional named actions are unbound by default to avoid shadowing vanilla bindings. Dodge uses a 30-tick cooldown and eight invulnerable ticks. Landing after a midair jump tracks the four-block peak drop and deals 20 damage with 0.75 upward impulse within 7.5 blocks, with native owner/ally filtering (see [player_moves.rs](../mods/saints-dragons/src/player_moves.rs)). A second airborne jump starts native fall-flying and cancels the pending shockwave; subsequent jumps request a 40–51-tick companion boost on an 80-tick cooldown. The R action reads the selected hotbar slot on the server: Dragonlord sword produces three timed damage pillars (50-tick cooldown), while Blood Tempest katana dashes at most 20 blocks using native collision checks and applies 2.65x attack damage with a five-jump lightning chain (60-tick cooldown). Released pillar models and chain arcs render through the companion; other dash and impact visuals remain approximate. Exact movement contact checks and persistent pillar entities remain pending.

A player wearing all four Dragonlord pieces ignores fire, explosions and falls
of 16 blocks or less. The Dragonlord sword sets what it hits on fire for eight
seconds. The server sees these through the generic `moddedmc:equipment` hooks.
[Dragonlord scenario](../tests/scenarios/p2as-saints-dragons-dragonlord-set.txt)

The Draconic Codex opens a standalone companion book from either hand or when used
on a dragon, with a text dialog fallback. It reads owner-specific records from the save, persists refreshed
loaded dragon stats, and tracks taming, death, and binder transfers. Selecting
a record opens physiology and released ecology text; the owner can confirm
removal of a record without destroying its dragon or binder. Gender and
biome are included when available (the latter via the active generator's
biome list and a loaded-block membership check). Binder capture snapshots
the live dragon before discarding it, committing its bound record only after
discard succeeds. The companion draws the released background, tabs and stat
icons, supports scrolling, ecology sections, typed ally controls and periodic
refresh, and displays the effective armor attribute when available. Portraits
use the released species/age framing and mouse rotations, live display clips
or the released static baked poses with saved textures. Ecology pages draw
item stacks and the ready brushing indicator cycles every three ticks.
Cross-dimension discovery remains outstanding; in-client visual parity has
not been verified.
Destroyed filled binders now remove their matching Codex entry through a
stack-NBT and cause callback on irreversible dropped-item destruction, including
age despawn; pickup and chunk unload do not invoke it.
Owned adult Cindervane, Atroxiia and Stegonaut accept saddles and then
chests, preserve both attachments in entity and binder data, and drop
the attachments on death. Their rider inventory now uses a managed entity-backed
transaction with typed saddle and chest slots, and 15/10/15 cargo slots respectively.
Chest removal spills cargo and saddle removal is blocked while a chest is attached.
Cargo persists with the entity and binder snapshots. The companion intercepts
the vanilla inventory mapping for a controlling rider of a cargo rig; the
legacy rebindable I action also works. A committed attachment change schedules
the new view after the transaction releases its locks. The typed saddle/chest
slots have a native limit of one, including shift-click from a larger stack.
The companion uses the released dragon inventory atlas and slot layout.
[Rider cargo scenario](../tests/scenarios/p2-rider-cargo.txt) (the earlier pass-18 fixture passed; the expanded fixture is not yet run).
Armor and sword active abilities use companion actions and equipped-slot reads ([player_moves.rs](../mods/saints-dragons/src/player_moves.rs)); katana chain lightning uses a synchronous successful direct melee hit callback
(once per attack, including lethal hits), and attackability, mutual alliance
and generic tame/ownable target checks. Attributed damage is available.
In 0.9.88, `DragonMeleeHitContext.observeResult` calls
`BloodTempestKatanaAbility.onSuccessfulKatanaHit`: the chain visits up to five
distinct targets, choosing the nearest bounding box within eight blocks of
each previous target's center, excluding electricity-immune targets. It deals
10 player-attributed attack damage initially, multiplied by 0.75 each jump;
if no first jump exists, it attempts the same damage on the original target
if still eligible. The custom five-tick Blood Tempest lightning arc now uses
the release's three red ribbon layers with grow/flash/retract; Raevyx uses
three blue-white layers with seeded flicker/fade. The release's electric spark
midpoint particles remain. [Chain regression scenario](../tests/scenarios/p2-katana-chain.txt).
The rendered appearance and timing need a real-client check.
Swarm pacification reads all four equipped slots in [swarm.rs](../mods/saints-dragons/src/swarm.rs).
All twelve armor items declare native equipment slots, equip sounds, durability,
repair ingredients and attributes. The eight Blood Tempest and Dragonlord pieces
read the released armor, toughness, knockback and (Dragonlord) max-health settings
at registration. Dragonlord fire/blast immunity requires the released full-set
100-point threshold, and both epic sets no longer inherit dropped-item fire
immunity from a netherite carrier. Custom worn armor rendering is still pending
companion support. Regression tests cover settings and equipment defaults;
runtime and client verification remain pending.
[Codex scenario](../tests/scenarios/p2ad-saints-dragons-codex.txt)
[Standalone typed ally scenario](../tests/scenarios/p2-codex-screen.txt) (pending coordinator run)
[Codex portrait and ecology payload scenario](../tests/scenarios/p2-codex-portraits.txt) (pending coordinator run)
[Codex detail and binder removal scenario](../tests/scenarios/p2c-items.txt)

The Codex Ally tab saves up to ten online players by UUID per owner, shared
across all their dragons and dimensions and persisted through world saves.
All eight dragon combat filters and recruited Ivy honor the owner's list and
the ownership of mod companions; Cindervane's fire aura and Stegonaut's live
and portable buffs also use the released owner/ally rules. The companion accepts typed names for add/remove; the fallback dialog
uses a paged online-player selector and supports offline removal. Native pet
ownership and scoreboard alliances are also checked. Operator
level two /dragonally add, remove, list and clear use typed entity and string
arguments and server-wide player lookup.
[Dragon ally command scenario](../tests/scenarios/p2-dragonally-command.txt).
[Global ally scenario](../tests/scenarios/p2-ally-list.txt) (pending coordinator run).

Ivy's spawn egg creates the saved `saintsdragons:ivy_oleander` entity. The
asset pack includes her original rig. The server reads the 25 released
dialogue definitions and presents their English text and choices in a pack-defined
companion dialogue screen. The Cindervane quest can recruit Ivy, the owner can cycle her
follow, stay and wander orders, and the recruited dialogue offers a plushie
bound to Ivy and her owner. The plushie recalls loaded Ivy in the same
dimension and sends the teleport sound and particles. The stock-client
scenario followed the recruitment dialogue, earned the plushie, verified
its UUID after recall on a restarted server, and rejected a different player.
Her companion inventory uses the released texture and positions with four armor slots, a
weapon slot and 27 storage slots, restricted to her recruited owner within
eight blocks. Inventory transactions persist by Ivy's UUID. Equipment affects
melee damage and armor attributes. Recruited Ivy retaliates against attackers
and protects her owner while following, with the released boxing and sword
attack timings and melee animation clips. The inventory does not yet provide
automatic shift-click routing, live vitals or the Ivy preview. The released dash and lethal-hit downed entry, and merchant close dialogue resumption, are implemented in [ivy.rs](../mods/saints-dragons/src/ivy.rs). While following, Ivy now responds to fresh owner attack history, prioritizing retaliation and owner defense, and can resume targeting after recovery. Named tags are refused without consumption. Passive cooked edible food recovery starts below 20 health, consumes a storage item at tick 14 of a 20-tick animation, heals eight health, and has a 100-tick cooldown. A bound Stegonaut binder in her inventory supplies the same portable aura as a player's binder when Ivy is within the owner's 16-block search area. [Named-tag refusal and merchant close scenario](../tests/scenarios/p2-ivy-merchant-close.txt) (pending coordinator run). The ranked verification below covers equipment Mending, milk and combat retreat recovery, friendly-hit handling and venom. Water clutch and chatter still have open checks.
The dialogue screen submits a custom name on the existing typed pack-screen
action and persists it in player memory. It uses the released dialogue atlas,
scrollable choices, and server-side nonce validation. The current host input
transport restricts names to 64 ASCII characters; client camera, typewriter,
voice timing, cross-dimension recall and complete localization remain pending.
[Ivy dialogue screen scenario](../tests/scenarios/p2-ivy-dialogue-screen.txt)
(pending coordinator run).
[Ivy recruitment scenario](../tests/scenarios/p2ae-saints-dragons-ivy.txt)
[Ivy companion scenario](../tests/scenarios/p2az-saints-dragons-ivy-companion.txt)

Ivy's boxing and sword dashes use the released moving-target pressure,
retreat direction, action durations, impulses and cooldowns. Saved downed
state supports a 90-second bleed-out, three finishing hits, owner revival
interactions, healing and the 30-tick arise animation. The final damage hook
allows recruited Ivy to enter downed at one health on a lethal hit after
mitigation, except for damage that bypasses invulnerability. Varasuchus
halves drowning damage using the same hook. Tailguard parry is wired to rider ability input in [combat_varasuchus.rs](../mods/saints-dragons/src/combat_varasuchus.rs). Ivy consumes one stored Totem of Undying before entering
downed on lethal damage that does not bypass invulnerability, restores one
health, and receives the released regeneration, absorption and fire resistance
effects after the damage commits. Inventory revision checks prevent stale
open menus from restoring consumed items; the owner must reopen the menu.
Ivy broadcasts vanilla entity event 35, plays the released sound and clears all active effects. The Java release saves Ivy herself, not her owner.
[Ivy companion scenario](../tests/scenarios/p2az-saints-dragons-ivy-companion.txt)
also covers a persisted totem and the subsequent lethal hit without it.
The host also
lacks full aggro-memory clearing and heal-event interception. The
[Ivy downed scenario](../tests/scenarios/p2ba-saints-dragons-ivy-downed.txt)
seeds the saved state to exercise its supported behavior.
[Final damage scenario](../tests/scenarios/p2bc-saints-dragons-hurt-final.txt)
exercises natural downed entry and drowning damage.

## Released creative tab

Checked entries have an item registration in P2. Each still needs its original behavior and appearance checked.

- [x] `ModItems.RAEVYX_BINDER`
- [x] `ModItems.CINDERVANE_BINDER`
- [x] `ModItems.STEGONAUT_BINDER`
- [x] `ModItems.VARASUCHUS_BINDER`
- [x] `ModItems.IGNIVORUS_BINDER`
- [x] `ModItems.VOLITANS_BINDER`
- [x] `ModItems.NULLJAW_BINDER`
- [x] `ModItems.ATROXIIA_BINDER`
- [x] `ModItems.DRACONIAN_CONTROLLER`
- [x] `ModItems.DRACONIC_CODEX`
- [x] `ModItems.DRAGON_BRUSH`
- [x] `ModItems.GOLDEN_DRAGON_BRUSH`
- [x] `ModItems.SCALE_PLUCKER`
- [x] `ModItems.HEARTY_DRAGON_MEAL`
- [x] `ModItems.CREATIVE_DRAGON_TAME_MEAL`
- [x] `ModItems.CREATIVE_DRAGON_GENDER_WAND`
- [x] `ModItems.CREATIVE_DRAGON_VARIANT_BRUSH`
- [x] `ModItems.RAW_MOOP`
- [x] `ModItems.COOKED_MOOP`
- [x] `ModItems.BUCKET_OF_MOOP`
- [x] `ModItems.RAW_MOSSBACK`
- [x] `ModItems.COOKED_MOSSBACK`
- [x] `ModItems.RAEVYX_SCALE`
- [x] `ModItems.RAEVYX_WING_HIDE`
- [x] `ModItems.RAEVYX_WINGTALON`
- [x] `ModItems.CINDERVANE_SCALE`
- [x] `ModItems.STEGONAUT_SCALE`
- [x] `ModItems.VARASUCHUS_SCALE`
- [x] `ModItems.IGNIVORUS_SCALE`
- [x] `ModItems.IGNIVORUS_TOOTH`
- [x] `ModItems.IGNIVORUS_WING_HIDE`
- [x] `ModItems.IGNIVORUS_HEART`
- [x] `ModItems.VOLITANS_SCALE`
- [x] `ModItems.VOLITANS_SPINE`
- [x] `ModItems.ATROXIIA_SCALE`
- [x] `ModItems.DRACONIAN_FLESH`
- [x] `ModItems.RAEVYX_EGG`
- [x] `ModItems.CINDERVANE_EGG`
- [x] `ModItems.STEGONAUT_EGG`
- [x] `ModItems.VARASUCHUS_EGG`
- [x] `ModItems.IGNIVORUS_EGG`
- [x] `ModItems.VOLITANS_EGG`
- [x] `ModItems.ATROXIIA_EGG`
- [x] `ModItems.IVY_OCTOPUS_PLUSHIE`
- [x] `ModItems.SEARING_COAL`
- [x] `ModItems.ANCIENT_DRAGONITE_FRAGMENT`
- [x] `ModItems.DRAGON_SEAL_STONE`
- [x] `ModItems.DRAGON_BINDER_CORE`
- [x] `ModItems.RAW_WORLDROOT`
- [x] `ModItems.WORLDROOT_INGOT`
- [x] `ModItems.WORLDROOT_SWORD`
- [x] `ModItems.WORLDROOT_PICKAXE`
- [x] `ModItems.WORLDROOT_AXE`
- [x] `ModItems.WORLDROOT_SHOVEL`
- [x] `ModItems.WORLDROOT_HOE`
- [x] `ModItems.DRAGONHEART_CHUNK`
- [x] `ModItems.DRAGONHEART_ALLOY`
- [x] `ModItems.ARROW_OF_VENOM`
- [x] `ModArmors.DRACONIAN_HELMET`
- [x] `ModArmors.DRACONIAN_CHESTPLATE`
- [x] `ModArmors.DRACONIAN_LEGGINGS`
- [x] `ModArmors.DRACONIAN_BOOTS`
- [x] `ModArmors.BLOOD_TEMPEST_HELMET`
- [x] `ModArmors.BLOOD_TEMPEST_CHESTPLATE`
- [x] `ModArmors.BLOOD_TEMPEST_LEGGINGS`
- [x] `ModArmors.BLOOD_TEMPEST_BOOTS`
- [x] `ModItems.BLOOD_TEMPEST_KATANA`
- [x] `ModArmors.DRAGONLORD_HELMET`
- [x] `ModArmors.DRAGONLORD_CHESTPLATE`
- [x] `ModArmors.DRAGONLORD_LEGGINGS`
- [x] `ModArmors.DRAGONLORD_BOOTS`
- [x] `ModItems.DRAGONLORD_SWORD`
- [x] `ModPotionItems.POTION_OF_TIDEGUARD`
- [x] `ModPotionItems.POTION_OF_SEARING`
- [x] `ModItems.BLEEDING_BOLT_MUSIC_DISC`
- [x] `ModItems.MOSSBACK_MUSIC_MUSIC_DISC`
- [x] `ModItems.IGNIVORUS_INCUBATOR_BLOCK`
- [x] `ModItems.DRAGONHEART_ORE`
- [x] `ModItems.DRAGONHEART_ALLOY_BLOCK`
- [x] `ModItems.DRAGONHEART_BLOCK`
- [x] `ModItems.DEEPSLATE_WORLDROOT_ORE`
- [x] `ModItems.WORLDROOT_BLOCK`
- [x] `ModItems.RAW_WORLDROOT_BLOCK`
- [x] `ModItems.DRACONIAN_PELLUCIDA`
- [x] `ModItems.DRACONIAN_NUCLEUS`
- [x] `ModItems.DRACONIC_CRUCIBLE`
- [x] `ModItems.RAEVYX_SPAWN_EGG`
- [x] `ModItems.CINDERVANE_SPAWN_EGG`
- [x] `ModItems.STEGONAUT_SPAWN_EGG`
- [x] `ModItems.VARASUCHUS_SPAWN_EGG`
- [x] `ModItems.IGNIVORUS_SPAWN_EGG`
- [x] `ModItems.VOLITANS_SPAWN_EGG`
- [x] `ModItems.NULLJAW_SPAWN_EGG`
- [x] `ModItems.ATROXIIA_SPAWN_EGG`
- [x] `ModItems.MOSSBACK_SPAWN_EGG`
- [x] `ModItems.LATCHER_SPAWN_EGG`
- [x] `ModItems.WINGED_SPAWN_EGG`
- [x] `ModItems.WHETTLED_SPAWN_EGG`
- [x] `ModItems.DRACONIAN_SWARM_SPAWN_EGG`
- [x] `ModItems.MOOP_SPAWN_EGG`
- [x] `ModItems.IVY_THE_MERCHANT_SPAWN_EGG`

## JAR data folders

| Folder | Files |
| --- | ---: |
| `advancements` | 84 |
| `damage_type` | 1 |
| `dialogues` | 25 |
| `draconic_crucible` | 1 |
| `dragon_attributes` | 8 |
| `dragon_chest_loot` | 3 |
| `dragon_variants` | 8 |
| `ivy_chatter` | 9 |
| `ivy_trades` | 1 |
| `loot_tables` | 45 |
| `recipes` | 55 |
| `starcatcher` | 1 |
| `structures` | 7 |
| `tags` | 65 |
| `worldgen` | 19 |

## JAR resource folders

| Folder | Files |
| --- | ---: |
| `animations` | 35 |
| `blockstates` | 17 |
| `codex` | 16 |
| `geo` | 51 |
| `lang` | 2 |
| `models` | 146 |
| `particles` | 116 |
| `saintsdragons.png` | 1 |
| `shaders` | 3 |
| `sounds` | 259 |
| `sounds.json` | 1 |
| `textures` | 1046 |

Bound Stegonaut binders refresh portable Resistance I and Absorption I every 20 ticks with cleanup when removed. [Portable aura scenario](../tests/scenarios/p2-stegonaut-portable-aura.txt).

Dragon taming, hurt and combat particles, near-ground flight dust, Raevyx rend/dive dust and Atroxiia quake bursts are ported. [Particle scenario](../tests/scenarios/p2-particles.txt). Additional original particle emissions and renderers remain pending; several release textures are already used by [vfx.rs](../mods/saints-dragons/src/vfx.rs).

Moop swim and panic goals and water movement are ported. See the Moop scenario.

The host and companion expose semantic rider actions.

Raevyx rider abilities include storm tap, ground rend hold, beam, roar, flex and movement controls. [Scenario](../tests/scenarios/p2c-raevyx-combat.txt).

Issue #196: Raevyx rider and AI beam damage use the beam origin for knockback when only an endpoint overlaps the inflated target box, and exclude endpoint-only contact on the box's maximum face. Interior entries retain the contact position (`RaevyxBeamAbility.java:330-341,358-383`). Unit regression coverage; CI pending.

Volitans rider input and medium-specific movement are ported.

Volitans poison-ball release counts the shoot animation and sound trigger as the first of eight release ticks, matching VolitansPoisonBallAbility.java:90-123. Early release completes the 13 ready ticks without entering the hold loop; a later release fires seven ticks after the shoot cue. Both autonomous and mounted actions use the same timing (unit regression coverage; CI pending).

Volitans ultimate impact retains the `slammed` flight-controller trigger for the full 34-tick released clip, independently of the 20-tick combat recovery, allowing locomotion to resume without truncating the impact animation (`VolitansUltimateAbility.java:154-184`, `VolitansAnimationHandler.java:95-99`, `volitans.animation.json`, `animation.volitans.slammed`: 1.6667 seconds). Unit regression coverage; CI and real-client verification pending.

Nulljaw bite starts the released moving sound at the accepted ability startup for both AI and rider, with volume 1.0, pitch 1.0 and a 40-tick lifetime (NulljawBiteAbility.java:42-50). The shared entity-audio path replaces the one-shot packet (unit regression coverage; CI pending).

Varasuchus first-phase dash now starts its tail swipe as a moving entity sound with volume 1.0, pitch 1.0 and a 100-tick lifetime, independent of the 47-tick dash movement (Varasuchus.java:519-527). The second-phase dash retains its moving cue for the leap duration (unit regression coverage; CI pending).

Volitans ultimate admission requires explicit rider flight as well as airborne positioning, so walking off a ledge does not enable a slam (`VolitansUltimateAbility.java:69-80`, issue #196). Unit regression coverage; CI pending.

Issue #196: Mounted Volitans roar selects the ground or air/water variant from explicit rider flight and native water contact. A dry fall without flight retains the 64-tick ground roar and its control lock; flying or swimming selects the 33-tick variant (`VolitansRoarAbility.java:31-39,70-88,109-137`). Unit regression coverage; CI pending.

Volitans burrow exit now emits the release's rising dust column, radial terrain debris, trails and late dust at the corresponding recovery ticks; native body/eye water contact suppresses the damaging exit. Mounted dash admission respects ability movement locks, while compatible attacks can start during a dash. [Burrow scenario](../tests/scenarios/w1-sd-volitans-burrow.txt) (coordinator run pending).

Volitans mounted fall recovery now requires ascend input during a dry fall after an established ground or swim ride, rather than automatically entering flight off a ledge. It accepts the released one-block fall distance or -0.08 vertical velocity threshold, uses the 20-tick recovery takeoff with the species' 15-tick lift delay and 0.11 upward floor, and respects the existing ability input locks (DragonFallRecovery.java:36-62; RideableFlyingDragon.java:1280-1357; DragonTakeoff.java:47-95,110-124; Volitans.java:219,449-451,803-805). Initial airborne ride state is still inferred; the host's mounted fall-distance resets and existing delayed-lift movement approximation limit exact parity. CI and live verification remain pending.

Issue #196 remaining differences against 0.9.88: Volitans still uses vanilla cloud dust and lacks the animated mound, ground chunks, falling block renderer and simultaneous animation layers. Ignivorus mounted bite now exclusively uses its nearest-first body sweep, even when it misses (IgnivorusBiteAbility.java:117-134); bite reach and impulse follow the active rider or autonomous flight controller rather than physical ground contact (IgnivorusBiteAbility.java:99-100,112-115). A continuous grounded Ignivorus ride no longer enters flight merely by falling off a ledge (IgnivorusRiderController.java:45-65; Ignivorus.java:1450-1460). Ability movement locks now retain the current rider's explicit ground or flight state, matching the controller's use of `dragon.isFlying()` for movement (IgnivorusRiderController.java:45-65,150-172). Flight state on a new or otherwise interrupted rider session is still inferred; exact animated multipart collision and native knockback synchronization remain. Raevyx beam uses the available mouth locator/fallback rather than the original client animation transform; exact key-pitch flight control remains pending. Non-movement ability sound keys still use server timing instead of the original animation callbacks.

Ignivorus mounted roar now requires explicit flight or grounded-for-action support. Flight permits the cosmetic roar without magma waves; falling without flight or ground support rejects the ability (`IgnivorusRoarAbility.java:96-109,153-171`, issue #196). Unit regression coverage; CI pending.

Ignivorus fireball display and collision animation now share the release's three-tick minimum charge display, 25/50-tick tier transitions, and frozen charge tier during the 15-tick release (`IgnivorusFireballAbility.java:173-197`). Unit regression coverage; CI and live client verification pending.

Raevyx beam display leases now start at the active-section entry on tick 20 for riders and AI, matching the initial path computation in `RaevyxBeamAbility.java:102-116,276-294`, and renew every three ticks from that frame. The existing dive sonic ring emits on the first armed descending tick and after three cooldown ticks, matching `RaevyxDiveImpactAbility.java:82-122`. Exact animated mouth transform and live display validation remain pending.

Volitans ultimate slam now starts at -2.5 blocks/tick on the 25-tick startup boundary; acceleration by -0.15 per tick and impact detection begin on the following tick, matching `VolitansUltimateAbility.java:109-156`. Source review also confirms the existing bite/claw/gore damage windows (5/3/5–6), body sweep offset, orb ready/release durations and projectile lead/speed, burrow entry/exit timing (13-tick mound, 14-tick entry, exit mound/burst/dust at 26/28/50, 52-tick recovery), and ground/air-water roar effect and spine pulse windows. Native live animation and effect verification remain pending.

Nulljaw's existing bite track (5/2/10), mounted body sweep, damage-gated push, moving bite audio and forward teleport's swept clearance, passenger preservation and cooldown match the released ability classes and `Nulljaw.java:1031-1115`. Atroxiia's Helheim Quake now refreshes the three-tick rider control lock at activation and on every ability tick, including the ending tick, so directional input, turning and jumping remain locked for the remaining two movement ticks (`AtroxiiaHelheimQuakeAbility.java:73-121`, `Atroxiia.java:830-835`). The existing sweep/slam/swipe/bite hit tracks, Gungnir and precise strike nudges/damage frames, quake chain and impact timing, slither contact window and moving ability audio were compared against their released ability classes. The quake tail flash still needs a native companion renderer.

Issue #196: Volitans rider and AI breath sections capture their configured water/poison damage, poison duration and poison level at emission. Zero damage skips the attack while water push and eligible poison effects remain independent; zero duration or poison level disables the effect. Java: `VolitansBreathStream.java:44-51,75-93`, `Volitans.java:2129-2136`. Unit regression coverage; CI and live verification pending.

Volitans breath sections now use the released 5×5 expanding collision lanes, continuous intersections with growing lane bounds, independent terrain clipping, and the 27-step drag-limited travel profile. Water lanes clip against native lava surface heights and collect touched fire/lava cells before any terrain writes; poison lanes do not clip against lava. Entity hits share a UUID-based two-game-tick interval across all emitted sections, with one attempt per target per tick. Water push follows the first contacting lane and Fire Hydrant credits the controlling player before the owner. Java: `ExpandingBreathSection.java:47-68,113-250`, `SweptBreathStream.java:39-63`, `VolitansBreathStream.java:35-51,68-127`. Deterministic collision regression cases cover partial walls, growing bounds, terrain ties and the released range. Live gameplay and particle clipping remain unverified; the stock particle/ribbon presentation is approximate.

Terrain contacts now also mark the original active or deferred combat-learning trial, without marking unrelated trials as hits (`VolitansBreathStream.java`, `DragonCombatLearning.java:211-218`). Underwater spawn selection requires a known contiguous highest fluid column; unavailable host cells cannot masquerade as dry boundaries (`VolitansUnderwaterSpawner.java:184-234`). Volitans hit-loot cooldown uses the native dragon's own tick age and begins only after a nonempty loot drop (`Volitans.java:1079-1080,1855-1869`). Successful operator config reload invalidates the merged dragon profile cache, so server-local JSON edits are picked up even without a datapack generation change. The existing datapack reload path and live attribute application are unchanged. Live spawning, drops and config reload verification remain pending.

Varasuchus rider combat and movement are ported.

Nulljaw's mounted teleport sends the vehicle snap and 128-particle portal trail to tracking companions, then corrects each passenger to the existing seat. The origin game event and both endpoint sounds follow 0.9.88. The [mounted teleport scenario](../tests/scenarios/p2-nulljaw-mounted-teleport.txt) passed on `6e3b3edd7` with Pumpkin `c6e282ad1` and pack SHA-256 `e27a3e2ec2226c8763b5754c82cdb9647c66451c5f83e2aed2e482a74be6ed45`. The bot checked packet order and seat positions for the full jump, the wall-limited jump and the blocked and cooldown presses. The real-client rider and observer checks are pending.

Stegonaut rider movement, melee and ground abilities are ported.

Atroxiia rider melee, movement and frost abilities are ported.

Issue #196: Atroxiia forward melee (including Slam and Swipe) uses the dragon's
yaw for the sweep origin when the rider's horizontal look length squared is
below 0.000001, while retaining the rider's actual attack direction. This
matches the released near-vertical aim fallback
(`DragonMeleeGeometry.java:28-54`, `AtroxiiaSlamAbility.java:72-80`,
`AtroxiiaSwipeAbility.java:71-79`). Unit regression coverage; CI pending.

Species-specific damage and terrain rules now use the host freeze-eligibility and damage-source calls: Atroxiia only freezes eligible targets; Nulljaw ignores direct shulker bullets; Volitans ignores pufferfish damage; wild Stegonauts cannot damage one another and their fall damage is scaled to 30% in the final-damage callback. Varasuchus rider claws break waterlogged solids subject to the same hardness cap as dry blocks, but leave liquid blocks alone. The host now retains excess freeze duration, but still applies the fall multiplier after mitigation and lacks the full dragon-specific terrain configuration. The [incoming-damage scenario](../tests/scenarios/p2-species-details.txt) passed on the integrated server.

Ignivorus rider movement and abilities are ported.

Cindervane, Raevyx and Ignivorus infer rider flight only when a controlling
session begins (including movement-locked starts): dry airborne mounts begin
in flight, grounded or wet mounts do not. A subsequent loss of ground contact
does not implicitly start flight. The released controllers select travel by
the dragon's explicit flying flag (CindervaneRiderController.java:41-42,71-72;
RaevyxRiderController.java:35-36,48-50; IgnivorusRiderController.java:45-46,155-156);
mount preparation clears landing without forcing flight
(RideableFlyingDragon.java:1088-1092). The port uses native ground/fluid contact
as an initial-state approximation. Cindervane, Raevyx and Ignivorus now recover a
dry non-flying rider fall on held ascend at one block of fall distance or vertical velocity
at or below -0.08, without the ground takeoff clearance check. Recovery uses
the 20-tick takeoff clip and 0.11 upward velocity floor instead of the standard
rider takeoff boost (DragonFallRecovery.java:36-63;
RideableFlyingDragon.java:567-571,1293-1297,1351-1357;
DragonTakeoff.java:47-62,91-92,110-124). Recovery shares the same eligibility
and lift window across all three species; existing rider movement locks also
block recovery during ground rend and leap (Raevyx.java:1209-1211;
Ignivorus.java:2137-2139). Regression coverage includes both
fall thresholds, held ascend, wet and ineligible rides, rider replacement and locked starts.

Cindervane rider combat now dispatches the owner's first-seat left-click, X melee toggle, R double bite, H volley, G hold/release Fire Body and Ctrl+4 flex through the companion. The released timings, cooldowns, forward bite sweep, slash grab motion and animated grab locator, rider-aimed volleys, fire aura protection, landing/forward crash blast and flex movement lock are implemented. Fire Body natural expiration now starts the 40-tick cooldown at the end of its 1-tick startup and 1000-tick active section, including rider input arriving before the next controller tick (0.9.88 `CindervaneFireBodyAbility.java:33-49,73-77`). Remaining gaps: exact flight transitions, native projectile entity and physics, complete elemental immunity, custom crash explosion and exact custom visuals. [Registration and manual companion scenario](../tests/scenarios/p2c-cindervane-rider.txt).


Fire Body samples terrain six times per tick with a 12% ignition chance. Magma Volley ignites eligible air in its 3-by-3 impact layer; a crash carves the released nine-block-radius parabolic imprint, preserves bedrock and obsidian and awards Tactical Nuke. Terrain honors mob griefing. [Terrain scenario](../tests/scenarios/p2-cindervane-terrain.txt).

Crash effects follow Cindervane.java:1336-1358: play the sound, sample the collider surface, emit the airborne layers and embers, then place the ground layers only on a resolved surface. Shared impact placement no longer invents a full-block surface when collision geometry is missing or does not intersect the vertical clip. Exact custom particle rendering and live client verification remain pending.

Grounded, ridden Fire Body advances vanilla furnaces by 4 ticks and smokers and blast furnaces by 6 per tick within a 3.5-block sphere, refreshes lit time to 20 and awards cook_with_fire_dragon on reaching total minus one. The serial content tick applies the generic host operation; exact flight transition modes and support probes still depend on the rider controller. [Furnace scenario](../tests/scenarios/p2-cindervane-furnace.txt).

Flight route search follows Java 0.9.88 AsyncDragonPathfinder: 128-block planning limit, 26 neighbors, weighted Euclidean costs, deferred shortcut validation and repair, 24-block shortcuts, four-block swept segments, 16-node goal sweep and 5000 confirmed node cap. The Rust content tick advances requests in round-robin slices (16 steps, 128 collision-cell reads, 350 microseconds), caching queried collision shapes rather than taking Java's whole-region snapshot. Swarm ignores Pellucida during planning; native movement remains carrier-dependent. Cindervane cruise/pack, Raevyx autonomous flight and swarm wander/pursuit consume the result, retaining immediate collision checks. [Flight route scenario](../tests/scenarios/p2-flight-route.txt) (pending coordinator run).

Ground AI follow-up: ground wander ranks each ten-candidate sample by the inherited grass and brightness preference, then applies roost constraints. Native navigation now distinguishes pending requests from failed or stuck paths. Nulljaw food temptation retains a player across ticks and follows the released parent/owner/tempt/breed/pack/wander order; see the [Nulljaw wander and temptation scenario](../tests/scenarios/w1-sd-nulljaw-wander.txt). Hearing uses source-specific expiry, event age and an eight-tick visual interruption window. Rescue eligibility checks species combat locks and launch clearance, and Cindervane uses the 23-tick takeoff and 34-tick landed recovery. Native path scoring, flight state and animation transitions remain approximations; live scenario validation is pending.

Hearing resolves up to three native projectile-owner links, stopping at a living source or unresolved owner as in `DragonHearingListener.java:162-181` (0.9.88). This lets nested projectiles share the correct source identity for recognition, owner filtering and awareness. Non-projectile traceable/ownable entities without a host owner query remain a limitation.

Ambient sound investigation now uses current visual contact rather than recognition, and still permits projectile sounds and sounds from the last attacker to trigger a search (`DragonInvestigation.java:139-158`). This prevents redundant searches for an already visible but unfamiliar source.

Hearing now matches the released float confidence and attenuation arithmetic, including the minimum-confidence comparison, and preserves the exact sound position when the uncertainty radius is below 0.15 blocks (`DragonHearingListener.java:75-93,213-221`). Event delivery timing and random sampling still depend on the host journal and mod RNG.

Projectile pressure now retains individual impact IDs across the 60-tick counting window reset, counts distinct impacts, and applies the three-tick duplicate cooldown when a recognized source has no distinct projectile ID (`DragonAwarenessMemory.java:113-148`, `DragonHearingListener.java:114-124`). Journal polling still approximates immediate Java event delivery.

Volitans and Varasuchus swim follow now scale their released 0.24/0.25 follow modifiers by the species swim speed (including Varasuchus configuration), with a 1.5x catch-up multiplier beyond 15 blocks (`DragonSwimFollowBehaviour.java:106-113`). The existing submerged-owner follow uses separate start/stop distances: 20/8 blocks for Volitans, 20/16 for Varasuchus, 10/8 for juveniles following an owner, and a 12-block cap on mounted-owner start distance (`VolitansBrain.java:139-145`, `VarasuchusBrain.java:151-152`, `DragonSwimFollowBehaviour.java:71-92,162-185`, `DragonBabyOwnerFollowTuning.java:4-5`, `DragonOwnerFollowTarget.java:17,42-45`). Follow transitions discard the previous route and stop with 0.8 motion damping. Parent selection, exact mounted/shore target positions, behavior eligibility and water handoff remain separate parity work.

Water escape roaming now searches the released four-block perimeter rings out to 24 blocks when the 28 random columns yield no usable target. Both searches choose the highest usable water within build bounds, with the released integer-origin offsets and continuous 12–36 block random distance (`DragonWaterEscapeBehaviour.java:333-420`). The Rust controller retains its whole-body clearance checks and local ascent as a last resort; exact async routing and live escape validation remain outstanding.

The no-original-assets Crucible and Nucleus item models reference the vanilla
26.3 block model files, which exist in the client JAR; the former item model
paths do not. The strict [fallback model scenario](../tests/client/pack/saints-dragons-fallback-models.txt)
for #1936 awaits a real-client run.

## Ranked remaining parity work (source audit at `f07c64d`)

Landing-site scoring (`DragonLandingSites.java:61-94`): autonomous and pack landing rank sampled columns by the released separation and distance weights, retain the first tie, and use water only as a fallback. Tactical landing searches dry columns within 24 blocks and 3.5 blocks vertically of the target; Volitans water entry uses a separate water-only search. Owner-follow landing scores columns within the owner-relative radius and height bound. Failed searches wait 100 ticks before retrying (`DragonAIMovementController.java:35,296-305,430-446`), including during Raevyx recovery flight; a changed destination clears the cooldown. Combat landing stall detection still approximates native route termination. Rust searches spread their scan across ticks with a fixed scoring origin.

Mounted Cindervane, Ignivorus and Raevyx now retain their species throttle,
takeoff/landing locks, dive momentum and barrel-roll visual state during a ride.
Rescue start also respects Cindervane flex and Ignivorus combat/recovery locks;
catching requires strict overlap with the inflated dragon body. The landing
column scan rejects unloaded cells and does not let water below an earlier
solid collision override the collision. Exact fluid-surface raycasts and
live rider/catch acceptance remain pending.

This audit compares the 0.9.88 Java source with the Rust and companion implementation on main. "Implemented" means code exists, not that a scenario or live-client check passed. Historical scenario reports above are retained; the current manual acceptance list is in [CLIENT-CHECKS.md](CLIENT-CHECKS.md#saints-dragons-0988). Rank prioritizes player-visible correctness and shared dependencies.

Pass 21 host motion: native pitch writes now feed aerial combat and swimming; air supply reads/writes and ordinary mob drowning ticks support water escape and species refill; native path done/reachability/stuck status feeds Volitans water-entry rejection. Exact controller and animation parity remains separate. [Air scenario](../tests/scenarios/p21-host-motion.txt) (pending coordinator run).

Issue #188 ordinary flight routes now recover progress by projecting onto the next seven path segments, follow a 6–24 block speed-dependent lookahead, stop at sharp horizontal corners, and fall back to checked next nodes, projections or bounded direct corridors. Blocked cached corridors request a replan; an exhausted partial route still cannot authorize unchecked motion. Completed routes retarget small objective changes from the last grid node with a live corridor sweep and a 24-block extension limit; blocked extensions become partial routes and request a replan. Java: `AsyncFlightController.java:105–118`, `AsyncFlightPathGeometry.java:24–96`, `AsyncFlightPathResolver.java:173–211,254–300`, `FlightRoutePolicy.java:8`.

The shared flight executor now checks the requested endpoint in three dimensions, cancels the route on arrival, uses the same tolerance for stuck detection, and brakes against the remaining distance to the endpoint even when steering via an intermediate point. Pass-through requests do not brake on approach. Ignivorus combat passes the released three-block request tolerance instead of its width-derived default. Java: `DragonFlightRequest.java:51–53`, `AsyncFlightController.java:97–101,260–289,362–366`, `AsyncFlightMovementExecutor.java:63–66,188–198`, `FlightMotionPolicy.java:33–37`, `IgnivorusAirCombatBehaviour.java:265–266,379–380,497–509`. Shared-executor requests retain an ARRIVED objective after clearing the pending path, preserve checked velocity on the arrival tick, settle with idle friction on later ticks, and return to IDLE on explicit stop. Track and dive share pursuit identity; new purposes may reset terminal recovery. Legacy waypoint-only callers and landing contact retain their own completion rules. Java: AsyncFlightController.java:55–58,173–199,228–240,260–289; FlightRoutePolicy.java:21–32. Focused regressions in `flight_route.rs` and `combat/air.rs` await CI; Raevyx pursuit uses the width-scaled default, beam tracking/steering uses two blocks, and committed maneuvers use five blocks with pass-through arrival (RaevyxAirCombatBehaviour.java:52,369–391,769–854,973–998). Raevyx takeoff tracks within two blocks; Volitans takeoff and breath maneuvers use three blocks, with pass-through on active passes; Cindervane, Ignivorus and Volitans pursuit/dive use the default and ordinary surface passes use 1.5 blocks (VolitansAirCombatBehaviour.java:283–315; IgnivorusAirCombatBehaviour.java:197–199,266,380,509; AirCombatMovementBehaviour.java:216–251; DragonSurfaceAttackFlight.java:137–142). Legacy owner/formation waypoint tolerances, exact tactical lane selection and live movement verification remain pending.

Autonomous landing now rolls only during established flight, retains its landing intent after an unsuccessful bounded site search, and tries level recovery flight along momentum (or yaw), checking the released 48/24/12-block ranges and turn order before searching around its new position. Recovery uses the existing swept body and route checks and reports cruise rather than landing while repositioning. Native Volitans water contact ends autonomous flight without requiring ground contact. Java: `AutonomousFlightBehaviour.java:76–88,192–209,254–262`, `DragonAIMovementController.java:413–447`, `DragonFlightSpace.java:171–188`. The tick-sliced site scan and recovery route timeout remain port approximations; exact landing scoring, controller retry timing, remaining request-purpose tolerances and live validation are outstanding.

Issue #190 breath collision follow-up: traveling Ignivorus sections query neighboring block cells for protruding collision shapes (such as fences extending above their owning cell), preserving the owning block for terrain effects. The core sweep still expires on unloaded terrain; unavailable neighboring cells are skipped. Regression coverage follows `ExpandingBreathSection.java:116-131,242-245`; CI and live gameplay validation remain pending.

Issue #201 server config: all dragon ability screen shakes now honor `[gameplay] screenShakeEnabled` (default true). Disabling it clears instantaneous and held entity shakes instead of emitting their configured intensity. Java: `SaintsDragonsConfig.java:65,231`, `DragonEntity.java:1242-1260`, `ScreenShakeComponent.java:32-35`. The setting is read at startup; client-side Dragonlord camera impulses and live verification remain separate.

Issue #201 juvenile feeding: tamed Varasuchus babies no longer receive the adult Hearty Dragon Meal regeneration effect. Growth-stunted babies still receive hunger and eating feedback but do not emit growth hearts; Raevyx separately emits its feeding smoke even when growth is stunted. Java: `VarasuchusInteractionHandler.java:189-209`, `DragonBabyComponent.java:92-114`, `RaevyxInteractionHandler.java:241-259`, `IgnivorusInteractionHandler.java:217-232`, `VolitansInteractionHandler.java:214-229`. Regression assertions cover the growth and regeneration branches; runtime verification remains pending.

Issue #194 Dragonlord fissure: nonpositive damage or radius skips the damage pass entirely, including entity queries and hurt calls, while the actor retains its normal particle and expiry schedule. Java: `GroundFissureEntity.java:65-81,157-164`. Regression assertions cover both disabled settings and the positive case; live verification remains pending.

Volitans reactive evasion uses explicit flight state, actual water contact, taming stun, active mobility locks and entity yaw. The shared AI/rider breath emission gate accepts one valid section per dragon tick, retains at most 28 breath sections independently of spine projectiles, and protects village defenders from water and poison breath. Nulljaw owner following uses owner eyes or mounted-root center for gaze, dragon age for bobbing, and ignores invalid retained targets; pack following retains movement requests across ticks using released distance/speed thresholds, refresh intervals and catch-up modifiers. Disabled custom spawners pause their interval counters. Java: `Volitans.java:2287-2340`, `DragonMovementCapable.java:28-31`, `VolitansBreathStream.java:123-126`, `SweptBreathStream.java`, `DragonEntity.java:2425-2435`, `DragonOwnerFollowTarget.java:136-157`, `NulljawFollowOwnerBehaviour.java:70-112,124-136`, `DragonPackFollowBehaviour.java:150-274`, `FlightMotionPolicy.java:23-26`, `CommonServerLifecycleEvents.java:46-58`. Focused regression assertions cover eligibility, request retention, gaze, emission ordering/capacity and paused spawning; live integration remains pending.

1. **Ignivorus collision and breath** ([#190](https://github.com/devmogged/moddedMC-rust/issues/190)).
   Explicit ability events drive breath, melee, leap impact, fireball and Skyfall collision clips.
   Phase transitions, rider bulldozing and accepted feeding/breeding also start
   their collision clocks at the action event. Generic hurt and hunting eat
   clips remain visual-only, as they use triggerAnim rather than
   triggerHitboxAnimation in HurtAbility and DragonHuntAndEatBehaviour.
   Breath impacts, movement clearance and bulldozing use an entity-attributed native block break.
   Breath aim now turns the head by the released rules and samples the mouth again before testing
   the shot. Moving flyers keep their body's flight heading. The breath sight check accepts a
   collider at the target's contact point and still rejects an earlier obstruction. Collision
   takeoff and touchdown now follow the active autonomous, combat and rider controllers instead
   of treating a jump, knockback or unsupported fall as flight. The released collision selector
   uses glide/flap during landing rather than the render-only landing blend. Exact flight effort,
   interaction clock alignment and general non-projectile part damage still need verification.
   The [breath](../tests/scenarios/p21-ignivorus-breath.txt) scenario confirmed retained aim,
   shared breath energy and close-range cancellation. The
   [multipart](../tests/scenarios/p21-multipart-pose.txt) scenario recorded 100 to 66.12 health
   after a projectile hit at each of two yaws. Inspect the adult and juvenile outlines in game.
2. **Projectiles and impacts** ([#194](https://github.com/devmogged/moddedMC-rust/issues/194)).
   The shared original-assets ember burst covers Cindervane fireball/crash and Ignivorus charges and magma pillars.
   Cindervane uses a native crash explosion with protected living targets, then applies the configured blast
   damage separately and attributes the crash imprint to the dragon.
   The [species damage scenario](../tests/scenarios/p2-species-details.txt) confirmed that Nulljaw
   rejects a direct shulker bullet and still takes damage from an arrow with the same shooter.
   It also confirmed Volitans' pufferfish damage veto and Stegonaut's fall damage multiplier.
   Blast filters include the native alliance check used by DragonEntity.isAlly.
   Volitans poison orbs end trail emission on the impact tick. Ignivorus ignites
   terrain before resolving combat learning for the shot.
   Accepted dragon damage now records the living causing entity, direct living entity, or
   direct projectile's resolved living owner in that order, independently of native anger flags;
   a player attacker also receives the encounter advancement (DragonEntity.java:1377–1394).
   Native projectile owner UUIDs are now exposed independently of loaded entity IDs.
   Dragon retaliation, perception, family defense, rider damage checks, Nulljaw interception
   and venom-arrow checks resolve those references in their current world. Unloaded or
   cross-world owners remain unrecognized rather than becoming unrelated attackers.
   Remaining server work includes exact incoming projectile pre/post-hit handling,
   and some ability-stat overrides. Fissures and ordinary cracks use their separate released growth and fade curves. Other impact layers
   still need visual parity and the decals need a live-client check.
   Atroxiia, Stegonaut and Volitans now reject hits while dying. Taming
   stun and Volitans' invulnerability checks recognize the native bypass tag,
   and Raevyx clears fire for tagged lightning sources as well.
   Atroxiia's stun-threshold hit bypasses projectile evidence, matching its override before
   DragonEntity.hurt. Accepted tamed-dragon damage immediately refreshes the Codex record.
3. **Aerial and ground movement** ([#188](https://github.com/devmogged/moddedMC-rust/issues/188), [#189](https://github.com/devmogged/moddedMC-rust/issues/189)).
   Landing searches honor the reference height, first obstruction and source-water footprint.
   Shore exit uses released momentum, lift and the collision-assisted boost.
   Ground wander uses native destination sampling and the released animal grass and light scores.
   Ignivorus and Varasuchus filter the native candidate against their roost boundaries. Ivy uses the
   ordinary stroll radii and pauses wander during dialogue and boxing.
   The [ground-wander scenario](../tests/scenarios/w1-sd-ground-wander.txt) confirmed that a wild
   Stegonaut moved over three blocks from its spawn while remaining on its stone platform.
   The [flight steering scenario](../tests/scenarios/p21-flight-steering.txt) confirmed that
   Cindervane and Volitans rose at least four blocks above their starting position after a
   hostile Husk attacked from above. Wider-range takeoff remained inconsistent in earlier runs.
   A [solitary Nulljaw](../tests/scenarios/w1-sd-nulljaw-wander.txt) floated, moved from its
   spawn without a pack and approached a player holding chorus fruit in the offhand.
   Volitans combat takeoff tries a body-clear forward lane before the vertical fallback,
   holding position when both lanes are blocked. Volitans melee uses the
   target body's three-dimensional center. Aerial poison orb and roar begin
   their own approach on admission and retain their released speed and bob.
   Ignivorus breath passes brake against the current target position using the
   configured flight-speed attribute, update thrust between course refreshes,
   and retain pass-through arrival. Fireball approaches lead the fleeing
   target's horizontal course and height, with alignment-based thrust capped
   by the released approach modifier. Alignment feedback uses the preceding
   ability tick in the Rust goal loop; live verification is pending.
   Raevyx beam setup now tracks the predicted fleeing target's course, applies
   attribute-scaled braking and pursuit, steers active passes by the smoothed
   shot direction, and commits water passes to source-derived entry/exit lanes
   with clearance checks and firing alignment. Live combat verification is pending.
   Tamed flying dragons walk first, launch for airborne owners or sustained ground-route
   failure, follow the owner's root vehicle, and land using owner-relative clearance,
   stable ground contact and owner speed. The tactical search and Volitans water-entry
   search now use their distinct released bounds and surface requirements. Live acceptance
   of these transitions, remaining approach/recovery details and goal arbitration is pending.
   Flying species walking toward their owners scale the walk/run request by distance
   and cap it at the released 1.0/1.6 modifiers (`DragonFollowOwnerBehaviour.java:468–475`);
   ground-only species retain their fixed 0.7/1.1 modifiers. Failed owner landing searches
   try the released six radial approach positions, retaining a usable approach until it
   expires or the owner moves. Active abilities pause following and stale flight state expires.
   The wider [combat flight scenario](../tests/scenarios/p2-combat-ai-air-species.txt) passed for
   Cindervane, Raevyx, Volitans, and Ignivorus. Each left the solid platform,
   hit its elevated attacker, and returned to native ground contact after the attacker died.
4. **Perception and rescue** ([#189](https://github.com/devmogged/moddedMC-rust/issues/189)).
   Rescue checks the first collider and fluid surface, uses the released minimum drop, and skips water.
   Scent uses the dragon's expanded body bounds and horizontal range, native line of sight,
   and the released independent horizontal offsets and capped vertical uncertainty.
   The scent sensor runs only for Atroxiia, Ignivorus, Raevyx, Varasuchus and Volitans.
   Its cooldown starts when assessment starts. Water contact skips the stationary assessment,
   and other assessments finish before checking whether the source is recognizable.
   The [scent scenario](../tests/scenarios/p21-scent-assessment.txt) recorded Varasuchus
   starting its assessment while a stone wall blocked sight of the player.
   Breeding and active attacks suppress a scent scan, and disabling hunger decay suppresses prey scent.
   Hearing stops for dying dragons, compares recent target observations across source changes,
   and expires seen projectile identities even without subsequent projectile observations.
   Raevyx taming stun also blocks shared free movement and rescue admission.
   Remaining work includes retained-target lifecycle, movement generation and retry semantics, and
   live rescue activation edge cases. Rescue now submits its predicted intercept to the shared
   braking flight controller and keeps the dragon's momentum on a successful catch.
   Projectile sensing falls back to the native entity age
   and previous position if the combined snapshot is unavailable. Raevyx recognizes a mounted player
   as its combat source even while pursuing the mount. The [perception scenario](../tests/scenarios/p2-senses.txt)
   passed owner-attack acquisition, loss and reacquisition across a wall and invisibility, and
   wakeup from a distant explosion without damage.
   In the [rescue scenario](../tests/scenarios/p2-dragon-rescue-fluid.txt), the same wandering
   Ignivorus let the bot land in water and mounted it during the subsequent fall above dry ground.
5. **Rider cargo and Ivy care** ([#201](https://github.com/devmogged/moddedMC-rust/issues/201)).
   Cargo transitions, cross-dimension Ivy recall, kill experience and inventory Mending are implemented.
   Ivy skips experience orbs during their first three ticks, matching the released pickup check.
   The [recall scenario](../tests/scenarios/p2ae-saints-dragons-ivy.txt) recruited Ivy,
   kept the bound UUID after restart, recalled her to the Nether and back without a duplicate,
   and rejected use by another player.
   The recovery scenario gave Ivy a four-XP orb and her stored Mending sword went from
   12 damage to 4. Cooked chicken raised her health from 11 to 19. Cross-dimension Codex
   state and other consumable timing still need verification.
   Recruited Ivy also placed water during a fall, cleared the water afterward and retained full health.
   The [species scenario](../tests/scenarios/p2-species-details.txt) confirmed that a controlling
   player advances Nulljaw's hunger counter twice as fast as an empty seat.
   The [rider cargo client fixture](../tests/client/pack/saints-dragons-rider-cargo.txt)
   covers the inventory binding, chest removal and both screen states. Runtime validation is pending.
6. **Ivy combat and venom** ([#201](https://github.com/devmogged/moddedMC-rust/issues/201)).
   Native ammunition and friendly-hit ordering are implemented. The
   [venom and friendly attacks scenario](../tests/scenarios/p21-ivy-final.txt) passed
   the damage-veto assertions and confirmed that the venom arrow embeds and releases with the wall.
   The [species and Ivy scenario](../tests/scenarios/p20-species-ivy.txt) now passes after
   waiting for the test chunk to load and keeping the bot in its interaction position.
   Volitans rejected magic damage while poisoned and took it after poison was cleared.
   Wild Ivy's arrow applied Poison II and Blindness to the pillager.
   The [recruited recovery scenario](../tests/scenarios/p19-ivy-recovery-venom.txt) passed after
   recruiting Ivy through dialogue and stocking her inventory. She used milk to clear poison
   while keeping Night Vision, ignored the owner's attack, refused the name tag, and applied
   Poison II and Blindness to a hostile pillager.
   Wild and recruited Ivy use their respective combat food thresholds. Retreat counts the
   ten-tick cooldown after the nine-tick backstep and uses her facing if the attacker overlaps
   her. In the recovery scenario a separate wild Ivy kept her retreat clip after her target
   died, then healed from 7 to 15. The venom rig, impact clip, carrier suppression, chatter and
   dodge still need live-client verification.
7. **Species abilities** ([#196](https://github.com/devmogged/moddedMC-rust/issues/196)).
   The port has a procedural head position fallback, oriented sonic rings, concurrent Volitans animation layers,
   released burrow dust and controller locks, and UUID-based projectile observations.
   Ignivorus now checks the takeoff corridor and measures dive range horizontally from the target
   or its mount, using the current body center for the height advantage. Descending intercepts
   keep six blocks of clearance above a known floor. Remaining work includes animated melee targeting,
   exact Raevyx beam alignment,
   Volitans animation/movement arbitration and projectile recognition.
   Raevyx's beam sight test now permits a collider at the target contact itself while
   retaining rejection of earlier obstructions (DragonCombatAim.java:201–205).
   Raevyx retains a chosen water-pass lane, rechecks clearance and breaks away from
   blocked or overextended passes. Volitans uses the released six-tick aerial breath
   course, firing-distance braking and recovery leg; its AI aims at the real target
   box with bounded turn rates and separate alignment and obstruction grace.
   Poison selection forces water after poison and poison after two water bursts when
   poison is useful. The new tactics require live combat acceptance.
   Varasuchus claw terrain damage now passes the dragon and observed block state
   to the native break operation, preserving drops and respecting block-change vetoes.
   The Ignivorus bite sweep is available to the ability-box overlay for both AI and mounted attacks.
   Mounted Raevyx now samples visual pitch from the flight controller, including key-pitch mode,
   vertical-input smoothing, and landing. Verify the resulting pose on a client.
8. **Family, sleep and roosts** ([#201](https://github.com/devmogged/moddedMC-rust/issues/201)).
   Maternal landing priority, native roost containment and defense, saved sleep pressure and command recovery
   are implemented. The [family scenario](../tests/scenarios/p2-family-spawn.txt) confirmed
   that the saved pending family spawned a linked juvenile once. The
   [care-state restart scenario](../tests/scenarios/p2-care-state-restart.txt) confirmed the breeding
   window and stun-state health persisted across restart. Ivy now keeps checking the record while
   another action suppresses her dance, as in `IvyTheDragonMerchant.tickDancing` (0.9.88).
   The [jukebox scenario](../tests/scenarios/p2-ivy-dance.txt) confirmed that Ivy stopped dancing
   when submerged and resumed on dry ground. Inspect sleep clips and measure indexed jukebox searches
   in a representative world.
9. **Camera, effects and animations** ([#199](https://github.com/devmogged/moddedMC-rust/issues/199)).
   Volitans burrow rumble, Raevyx authoritative beam perspective and dive-exit hold, Cindervane banking,
   equipment echoes, and the beam fast-line emitter are implemented.
   Magma Volley now uses the five released trail particle definitions with their
   flipbook timing, tint, friction and fade. The [fireball trail fixture](../tests/client/pack/saints-dragons-cindervane-fireball-trail.txt)
   checks actual client particle creation. Runtime verification is pending. Remaining work includes exact camera
   and rig blending, custom effect renderers, held equipment visuals and live client acceptance.
   Volitans poison orbs now emit both released trail particles using the original
   textures, half-tick flipbook frames, quadratic fade, growth and 0.94 friction.
   Asset-free packs retain the vanilla witch and spore fallback. The
   [poison orb fixture](../tests/client/pack/saints-dragons-volitans-orb-trail.txt)
   checks both custom particle IDs; live verification is pending.
   Ignivorus uses all three released fireball geometries, their original
   scale/center offsets, full-bright translucent rendering, and two-frame texture
   cycling. The companion emits the ordinary and charged trails locally from
   tracked display motion using the released particle textures and charge palettes.
   Volitans' cloud and secondary ground impact texture sequences are also staged.
   The stage-three fireball adds the released seeded camera-facing star flash,
   including its size, tint, spin, four-tick lifetime and one-tick pause.
   Live verification and exact ember aspect ratios remain.
   Atroxiia slither, Stegonaut ground slam and Raevyx ground rend now emit
   the released dragon dust through the companion. Slam and rend select
   viewers within the released 56/128-block distance of either the dragon or
   the particle. The existing private particle distance cap can still force
   a vanilla fallback at the edge of Raevyx's range. Client verification is pending.
   GeckoLib 5 loaded 49 models and 33 animation resources after the Blood Tempest armor was given a
   static clip to represent the release's empty animation file. Its worn appearance still needs a client check.
10. **Spawning, Crucible and advancement context** ([#201](https://github.com/devmogged/moddedMC-rust/issues/201)).
    Cindervane counts enabled creature entries from other mods along with vanilla entries. The
    Crucible exposes the eleven unsided slots and their stack counts to cross-mod queries.
    Ground spawn entries use the default custom mob's terrain rules and chunk-generation heightmap,
    with the registered body dimensions used for clearance. Breeding criteria now receive live parents
    and the juvenile when Nulljaw gives birth, preserving custom identity and the host's supported
    position and equipment checks. Volitans and Nulljaw count 60 active courtship ticks per parent
    and either parent can finish the courtship. The integrated breeding run confirmed a waterlogged
    Volitans egg with a parent-only criterion, and a single Nulljaw juvenile with a nearby-parent
    criterion. Its distant-parent and Volitans juvenile criteria stayed locked.
    The [natural spawn scenario](../tests/scenarios/p2aj-saints-dragons-natural-spawns.txt)
    found a wild Cindervane in jagged peaks with released appearance data. The
    [custom spawner scenario](../tests/scenarios/p2ak-saints-dragons-custom-spawners.txt)
    passed for storm Raevyx, lush-cave Stegonaut and underwater Volitans.
    The Crucible accepts stack-sized cross-mod insertions and extractions against
    its eleven physical slots. Stacked insertion tops up matching stacks before
    filling empty slots, and the whole change shares the managed menu state
    commit. Native hoppers retain their one-item transfer. Stack-sized transfers
    still need integrated verification with the [Create chute scenario](../tests/scenarios/p2-crucible-stack-automation.txt).
    Shaped jobs now restore native crafting remainders in their original slots
    and publish overflow only after the inventory commit. Idle loaded Crucibles
    refresh their shared screen state when the datapack generation changes.
    The [hopper scenario](../tests/scenarios/p2-crucible-automation.txt) transferred one raw iron into
    the grid, charged the Crucible and recovered one iron ingot from the output hopper.
    The baby-hit advancement uses the native pre-attack callback for Fabric's direct attack attempts
    and retains the Forge damage callback. The [advancement scenario](../tests/scenarios/p2aq-saints-dragons-advancements.txt)
    granted the Fabric criterion while the invulnerable juvenile's health stayed at 20.
    The Crucible has jaw animations, active texture and processing audio. Verify these on a client.
11. **Rider seats, Ivy screens and the Nucleus** ([#199](https://github.com/devmogged/moddedMC-rust/issues/199)).
    The companion has dialogue, names, active effects, the swarm HUD and a Nucleus rig. Verify seat rotations,
    Nucleus presentation and released UI behavior. Localization outside the existing translations and tooltip
    paths still needs review.
12. **Animation audio and projectile locators** ([#196](https://github.com/devmogged/moddedMC-rust/issues/196)).
    Step/flap keys use the GeckoLib clock, Raevyx and Volitans share bounded rider mouth reports, and the
    Volitans projectile uses the breath locator. Ivy's local animation cues use the released
    per-sound cooldowns. The [Ivy rig fixture](../tests/client/pack/saints-dragons-ivy-sound.txt)
    observed Ivy's recovery cue after a pillager attack on Fabric 26.3 with GeckoLib 5.5.7.
    The client reported zero render errors. Projectile locator accuracy and the remaining
    animation cues still need verification.
13. **Server config and datapack reload** ([#201](https://github.com/devmogged/moddedMC-rust/issues/201)).
    Raevyx dive audio, rider barrel rolls and the clickable login reminder are implemented. Loot and trade
    integer fields preserve Java decimal truncation and wrapping. Empty primary costs and empty results
    are skipped because the native merchant cannot represent them. Starcatcher Moop fishing requires
    Starcatcher. The [config reload scenario](../tests/scenarios/p20-dragon-config-reload.txt)
    confirmed the overridden stats and chest loot, persistence across restart and restoration when the datapack
    was disabled. The [Ivy offer reload scenario](../tests/scenarios/p2-ivy-trade-reload.txt)
    confirmed the new trade on the same merchant while retaining the released meal offer and excluding
    the trade with an unknown enchantment.
14. **Diagnostics and fallback models** ([#199](https://github.com/devmogged/moddedMC-rust/issues/199), [#1936](https://github.com/devmogged/moddedMC-rust/issues/1936)).
    Brain, path and vision snapshots expire individually after 40 ticks without
    an update. Changing worlds clears the snapshots and boxes while keeping
    the local ability-box toggle. Validate tracking and teardown in game.
    The asset-free Crucible and Nucleus use the existing 26.3 blast furnace and obsidian block models.
    Both model paths were verified in the vanilla client JAR. In the
    [strict client fixture](../tests/client/pack/saints-dragons-fallback-models.txt),
    the offline Fabric 26.3 client applied the asset-free pack and reported zero render errors.

### Branch verification

The `ws/m-dragons-5` server follow-up at `48f4b54dcf5b7974dcc5019362589d85f228a7bc`
pins Pumpkin `0cffda3cdb54c1c1bdd241cad2fe538a3b55d5b2`. Workspace formatting,
the ABI index check, strict all-feature Clippy, and all 918 Saints Dragons
all-feature unit tests passed. No integrated server or companion scenario was
run for this revision; the remaining differences above are not closed by
the unit gate.

The port uses the Fabric 0.9.88 release and its matching MIT source. The branch includes
PR #2305 head `e4fbea29977f4a59b637c8ebc88f39c33116ca5c` and the
`001528dd8` main snapshot. The original evidence used Pumpkin `8a94f1c1b2ad8b53695cfcf7558bdf0fde83c119`.

The follow-up merged main `385cbde4423b20141c4e8eb867bf57bc3c2f57d5` and pins
Pumpkin `4a266743605a8065034c680808cdec1f53dfb308`. Strict Clippy and all 903
Saints Dragons and 157 SDK tests passed at root `ab058bb349042348ead3552c67c67b4147798ee3`.
The merged host check and dev server and bot builds passed at `c2839adb09eb3c08e8fd381e9ac8c3077f6321be`.
The integrated server SHA-256 is `c89236bcc93358abd0cb43e7d8372370be219d8100a8723024df4349c8dea503`.
The native host check and dev server and bot builds passed before the merge at native
`e0df2fe0d2e36971950568f157139de075502930`. That server
(`7677933c092b943d23579c9ed4250d20d1f324fb95002b5d9b1933a2c1e3d0aa`) awarded a
vanilla cow criterion requiring a nearby parent and calf and rejected the distant-parent
criterion in `dragons-2-native-cow-criteria`. The older Saints Dragons pack verified
that Volitans remained in love on dry ground, laid a waterlogged egg after submersion,
and that Nulljaw gave birth to a 70-health juvenile with mob loot disabled. That run,
`dragons-2-breeding-dry-baseline`, verified the fixture mechanics before the native criterion run.

The next update merged main `74939d8ff64e0b8184f2e637307f5b0e45822d02` and pins
Pumpkin `33a16b9898673c21165dcdbabee20b74d5e89110`. Strict Clippy and the same
903 Saints Dragons and 157 SDK tests passed again. The host check and dev
server and bot builds passed. The new server SHA-256 is
`1276b04e39697c10c9b52135ec879ff0a28e4dafb5f5131606f3d7247006c07a`.
Main `6e7a2f02c31abd914cf13841709b0e02c3009a4a` was then merged. Its changes were
limited to Alex's Caves and Railways. The latest Saints Dragons gate passed strict
Clippy and the same 903 mod and 157 SDK tests. The live Ivy recovery cue passed on
Pumpkin `33a16b989` and pack `c55f1a88cbcaa12f79b626f4a50e51fb4732efc269c7e93245a433b18c39b469`
in client run `run-000001a24cd98a6c-190916d5d0084378b6969411336d70be`.
The three focused Pumpkin tests passed on `33a16b989`. They cover neutral terrain rules,
waterlogged cells, and live breeding distance tests in both parent orders.

Main `0509b30ddc94434c06d86aef04e5867ca09dde6c` advanced the branch to Pumpkin
`9ec38eeef1c4d4f2026edf0e8a2026f5f6fb3821`. The branch keeps the train's two new
`ContentV1` fields at offsets 216 and 224 and appends `trigger_bred_entities` at 232.
The ABI index and companion rig sound tests passed after the merge. The server scenario
records below identify their tested engine and package. Both feature build slots stayed
occupied during the post-merge Rust checks, so the latest engine pin and SDK layout still
need the merge train's build and runtime checks.

| Scenarios | Pack SHA-256 | Run directories under `run/` |
| --- | --- | --- |
| Projectile multipart, falling owner rescue, config and chest loot reload | `bbd0a76b4b24399d27c75737bcb274b68d1722c076b5a1efc0e8daec6813ccd4` | `m-dragons-multipart-e71`, `m-dragons-rescue-small`, `m-dragons-config-e71` |
| Ignivorus AI breath and juvenile attack advancement | `3fb830c70c44cb084c031045128c5a2cef84aa39cc98581cc36b19b1edc8aa7e` | `m-dragons-breath-husk`, `m-dragons-advancement-native` |
| Ivy offer reload | `683cedbfb62154f0aeab905179af234adac5338c882fa3812ec50b5b4e666f65` | `m-dragons-ivy-trade-ai` |
| Stegonaut ground wander, Crucible hoppers, family spawn, care restart | `825ab9eeb7496f73793e59d6d2309e2bc358b3e3f70a6718c8081c659918764f` | `m-dragons-wander-sprint`, `m-dragons-crucible-gated`, `m-dragons-family`, `m-dragons-care-restart` |
| Ivy combat, venom arrows and cross-dimension recall | `1be2d68b9be1b845e9bcdbf5548dbe5aa4ff9c81a5c0c1da11b6dc8a0841c433` | `m-dragons-ivy-venom`, `m-dragons-ivy-recall-pack` |
| Full roster persistence, perception, flight steering and solitary Nulljaw with the integrated server | `6a43d2dcd64a3669649928afb7697d3c92a32e6a9e38e7c490d93eab8e3de374` | `m-dragons-release-roster`, `m-dragons-perception-final`, `m-dragons-flight-facing-up`, `m-dragons-lone-nulljaw` |
| Four-species aerial retaliation, wild venom, and recruited Ivy recovery and venom | `ca757431a97ae0eeba8e1e5d1297a36cb78490e003750cdf445220ba092f36e6` | `dragons-2-air-unique-tags`, `dragons-2-integrated-species`, `dragons-2-ivy-mending-food` |
| Volitans egg-laying and Nulljaw live birth with wrapped parent-distance and child criteria | `44b95e3a5d2446e67c6907592f67eec6d479ff2f94f96135439cbe6abb1adbc6` | `dragons-2-breeding-context` |
| Storm Raevyx, lush-cave Stegonaut and underwater Volitans spawners | `44b95e3a5d2446e67c6907592f67eec6d479ff2f94f96135439cbe6abb1adbc6` | `dragons-2-custom-spawners` |
| Four-species aerial combat and landing, recruited Ivy care and venom, wild Ivy retreat, and Cindervane natural spawn | `91879c2072ac49063c87aacda3ea74b1b63cb7a6eb684eab7ce25e905cbccf0c` | `dragons-2-air-floor-ready`, `dragons-2-ivy-recovery-proof`, `dragons-2-natural-spawn-neutral` |
| Ignivorus AI breath aim, energy and close-range cancellation | `91879c2072ac49063c87aacda3ea74b1b63cb7a6eb684eab7ce25e905cbccf0c` | `dragons-2-ignivorus-breath` |
| Crucible input, charge, processing and hopper output on Pumpkin `33a16b989` | `91879c2072ac49063c87aacda3ea74b1b63cb7a6eb684eab7ce25e905cbccf0c` | `dragons-2-crucible-current-engine` |
| Nulljaw, Volitans and Stegonaut damage handling on Pumpkin `33a16b989` | `c55f1a88cbcaa12f79b626f4a50e51fb4732efc269c7e93245a433b18c39b469` | `dragons-2-species-damage-fixed` |
| Species damage handling and mounted Nulljaw hunger decay on Pumpkin `33a16b989` | `187fdc86dd838879762c3cd44da3e00d07efaa38922de7d940f513d75646e554` | `dragons-2-rider-hunger` |
| Volitans egg and Nulljaw live birth with advancement context on Pumpkin `33a16b989` | `187fdc86dd838879762c3cd44da3e00d07efaa38922de7d940f513d75646e554` | `dragons-2-breeding-final-pin` |
| Volitans and Mossback splash-potion immunity on Pumpkin `33a16b989` | `187fdc86dd838879762c3cd44da3e00d07efaa38922de7d940f513d75646e554` | `dragons-2-effect-veto` |
| Ivy jukebox dance, water interruption and resumption on Pumpkin `33a16b989` | `08deedc33fb04547eb5daf93a431e4bbbe68ffa4f8062630146b2e939ec01f1f` | `dragons-2-ivy-dance` |
| Recruited Ivy recovery, venom and water clutch on Pumpkin `33a16b989` | `08deedc33fb04547eb5daf93a431e4bbbe68ffa4f8062630146b2e939ec01f1f` | `dragons-2-ivy-clutch` |
| Varasuchus scent assessment and Ignivorus multipart hits with the collision rig bundled | `ca757431a97ae0eeba8e1e5d1297a36cb78490e003750cdf445220ba092f36e6` | `m-dragons-scent-confirmed`, `m-dragons-final-native-rig` |

Strict Clippy, 898 Saints Dragons tests, 156 SDK tests and the integrated server,
bot and harness build passed. The integrated server's SHA-256 is
`1f66727d263f8b1d201d7e870dd424e9e07ffda434c6721899660c320384046b`.
The companion's `CustomParticlesTest` and `ArcFramesTest` passed. The ember particle
definition and texture in the original asset pack matched their release JAR entries.
The asset-free client fixture used pack SHA-256
`7cbca5aa043c91f6d33f5bb0fe85b96e8fbc3ed253737bc428b1e67e7ddeacc6` and
client run `run-000001a24c269f67-68992034cd89460aa92b9442d2eafa2c`.
The same pack passed the [carrier bounds fixture](../tests/client/pack/saints-dragons-carrier-bounds.txt)
in `run-000001a24c2a57fc-08068cdf01574019b6a237bc1dce847f`.
The inspected screenshots show the adult and hatchling collision outlines at their distinct sizes,
alongside the ordinary ravager control. Picking, growth and returning to tracking range also passed.
