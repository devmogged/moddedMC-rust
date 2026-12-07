# Small Ships 2.0.2 (Fabric 1.20.1)

Issue: https://github.com/devmogged/moddedMC-rust/issues/198

Behavior reference: Modrinth release EVC4lV4p; upstream 1.20.1 branch
commit 628cb82ee0273a902409b80054d02392529272b1 (version 2.0.2).
The release is ARR. The Rust port can use stock Minecraft displays or load the
authorized release artwork at pack time from local inputs.

## Current parity checklist

Reference for this pass: the assigned Fabric 1.20.1 release source at
`628cb82e`, checked against the cached Java bytecode. Modrinth and CurseForge
also publish 2.0.2 for newer Minecraft targets, including Fabric 1.21.1.
This checklist follows the repository's pinned release artifact EVC4lV4p.

- [x] Audit all seven `*Entity` hull definitions against the registered items,
  profile, seats, hull/mast regions, container sizes and cannon mount tables.
  Cog (108 cargo slots / 4 guns), Brigg (162 / 6), Galley (54 / 2), Dhow
  (135 / 4), Drakkar (54 / 0), Caravel (81 / 4), Galleon (216 / 10).
  Galley and Drakkar have oars, Drakkar has shields and breaks ice, Dhow
  ignores hold load, and Galleon ignores cannon load.
- [x] Audit `Ship`, `Sailable`, the hull profiles and `WindManager`. Sail
  toggle/stages, wind and biome modifiers, rowing and signed propulsion are
  implemented. Stable seats and the saved helm gate control.
- [ ] Finish vanilla-placement and immersion parity, exact multipart movement
  and vessel-to-vessel ramming, NPC steering inputs, fence mooring and
  leash recovery.
  Kit placement now clips the five-block eye ray against actual loaded
  fluid shapes and solid colliders, including dry sites. Placement tests the
  released carrier against terrain and overlapping native bodies. The hull
  and mast parts apply once the ship spawns. The eye-ray veto follows the
  upstream eye-containment test using native pickable, non-spectator entities,
  including nonliving entities. Placement inflates pickable projectile
  bodies by one block, using the merged redirectable projectile tag and
  the shulker bullet override. Datapack-tagged arrows still depend on the
  native pickability predicate for the embedded-arrow exception.
  Hull translation uses a rotated solid
  volume rather than nine water-only samples. The actor settles toward
  the observed water surface or a solid floor with bounded vertical steps.
  Terrain sweeps and partial turn clipping now use the released square hull
  and mast parts, with separate axes for quay sliding. Foreign hulls and
  vanilla boats block translation and rotation. Ship-to-ship rams use
  projected part contact, closing speed, hull mass, the galley bow factors,
  crew damage, decaying shove and the shared rearm distance. The live bow
  collision shoved and damaged a stationary cog while leaving the attacking
  galley at full health. The two ship records are written independently.
  The released 1.25-block-tall carrier supplies body immersion and the
  inherited boat's top and bottom fluid probes. Motion uses separate source,
  flowing water, surface, dry and ground regimes. On land, the engine block
  friction is averaged across colliders touching the carrier's base, excluding
  lily pads. Vertical movement clips against the carrier as in the release.
  The carrier now
  accumulates native water-flow vectors over its contracted box before applying
  boat drag. The same scan accumulates lava separately and applies the
  release's hot-dimension and ordinary lava speeds without enabling sailing
  or buoyancy in lava. Unlocked propulsion owns horizontal movement while
  underway; currents still act vertically and on drifting locked or towed
  hulls. The live scenario verifies the unlocked drive cancels horizontal
  water drift and lava moves the unoccupied galley without lifting it.
  Multipart sweeps now clamp to native movement shape faces using the carrier's
  collision context. Translation slides along the larger axis first, and a
  hull already embedded in an obstacle can turn and move out. Turn and drive
  reuse the same terrain query.
  Ice and lily-pad breakthrough visits each released hull box, expanded one
  block horizontally, with its actual vertical extent and deduplicated cells.
  Custom hulls are scanned in bounded loaded-state batches.
  The separate native carrier box then resolves vertical movement before
  horizontal movement, as in the inherited boat. Lava contact uses the carrier's fluid scan, hurts the hull
  once per tick through normal damage and leaves a saved 15-second fire timer.
  Rain exposure at the carrier clears the remaining fire timer through the
  native biome and shelter checks. A locked or towed hull receives passive
  current before the boat drag and can slide with the flow. Live water drift
  checks for those two states remain.
  Propulsion, swim audio and wake particles use the contracted carrier contact.
  Propulsion and rudder input now require loaded water contact at the
  waterline, and are suspended while dry, towed or locked for dockyard work.
  Ship leads use named NBT compounds and store fence coordinates. The vanilla
  lead item hook can transfer ships to native fence knots or cast them off
  after the ten-tick delay. Fence moorings survive unloaded posts and restore
  when loaded; a missing post drops its saved lead. The merged pre-use hook
  handles empty main-hand and lead clicks. Native leads retain priority,
  and shearing handles ships and native entities on the same knot.
  Native stable seat policies search for a solid floor at each station,
  check rider clearance, and retain the configured fallback. Helm and NPC
  riders receive the ship's yaw delta; native yaw clamping applies.
  The helm lookup reads the native occupant of seat zero and checks the
  saved captain and driver policy. Other riders cannot take control when
  their passenger list order changes. The live seat scenario verified this
  after the captain dismounted. The native floor policy checks alternate
  rider poses, which still need a dedicated live check.
- [x] Audit `ContainerShip`, dockyard recipes and preview. All hold totals,
  components, live stale-page rejection, cargo fill and drop handling are
  present. Construction/repair/upgrade quotes are advisory.
- [ ] Finish paid dockyard construction, mounting/removal, upgrades, rename,
  sail banners and full repair, including time, reload, refunds and ownership
  of debited materials. Verify crash-durable hold/player transfers.
  Construction now debits all required physical player slots together with
  a saved block job, runs a loaded-tick timer, revalidates the water site, and
  publishes the finished actor through the host's journaled block-to-actor
  spawn. The water-site search and yard discovery now page through all
  loaded vessel candidates and compare their current hull geometry.
  Runtime and forced-crash scenarios for this path remain unverified.
  Construction and service jobs persist elapsed work ticks and emit the
  released 30-tick wood sounds and 10-tick crit particles at the yard.
  Paid hull and sail repairs and individual upgrade installs/removals now
  persist a timed block job and ship reservation using the guarded actor/block
  transaction. Combined repairs share the 160-tick base time, add the
  released damage-scaled hull time and 80 ticks for damaged canvas, and
  debit both materials in one job. Hull repair costs cap missing health
  at the hull maximum, including zero-health and sinking hulls.
  Sail repairs resolve the live wool item tag, allocating both repair rows
  together without reusing materials across overlapping tags. Finished removal refunds now use the
  host's journaled block-output transaction to replace the yard record and
  publish each legal stack together; a rejected output remains pending.
  Payment, reservation and actor completion use the existing v2
  actor/player/block transaction, whose host implementation checkpoints the
  participants and commits one durable decision before live publication.
  The cannon-install crash fixture covers the pre-decision, committed
  replay and retirement boundaries, and checks that the final yard shows
  one fitted cannon with exactly one input spent. The fixture passed all
  three crash boundaries on the integrated server.
  Cargo requires the durable managed-menu checkpoint. The exact page image,
  player inventory and cursor are settled by the host's actor transfer
  journal. An unchanged passenger tree is now preserved during both live apply
  and recovery. The crash fixture checks that a saved pig stays aboard across
  rollback and replay, and that the component-bearing stack is conserved.
  The forced-crash scenario passed with the pig mounted and all seven
  component-bearing diamonds conserved through rollback, replay, retirement
  and collection back into the player's inventory.
  Individual cannon slots now support paid installation and timed removal,
  returning one cannon at the yard. The server scenario verified payment,
  the timed reservation and completion of installation and removal. The
  dockyard supports a free rename from the held name tag and reset to the hull
  name. The companion's existing
  token-validated text editor supports free names up to 21 UTF-16 units;
  renaming is also allowed during the selected ship's own yard service.
  Cannon installation is exclusive to
  paid dockyard jobs; using a held cannon aboard no longer fits it.
  Individual shield anchors, staff/sail banners and sail dye now support timed
  dockyard work using the selected inventory slot. Removed shields and banners
  retain their exact item components in the saved refund. Legacy shield lists
  migrate to consecutive anchors. A stock-menu modification batch now combines
  distinct upgrades, cannon slots, shield anchors, banners and dye into one
  timed job, with aggregated debit and separately journaled exact refunds.
  Repairs remain separate. The batch menu selects each fitting's physical
  main-inventory slot independently, including different component-bearing
  stacks, and aggregates repeated uses of the same slot into one exact debit.
  An expired service lease remains reserved while its yard is unloaded or
  still holds the matching unfinished job. Shield fitting uses the reloadable item tag
  `smallships:mountable_shields`, which includes the released Epic Knights
  shield IDs as optional entries; addons can extend the tag. Both field and
  dockyard installation use it. A previously fitted shield remains removable
  if its tag membership changes. Stock item displays attach the exact saved
  shields to their Drakkar anchors and the saved sail banner to deployed canvas.
  The companion also renders their vanilla banner patterns on segmented mast
  cloth and reefed sail panels. Hull-specific release canvas placement and
  real-client checks remain.
  Field fitting also permits unlocked wrecks as in Ship.java:1225-1238.
  The next actor tick compares the saved shield record and physical hand
  slot together through the actor transaction, rejecting a changed slot,
  invalid player identity, full hull or newly reserved dockyard job.
  Paid shield work retains its admitted fitting across tag reloads, following
  DockyardBlockEntity.java:588-596, instead of rechecking admission at
  completion. Staff and sail banner jobs validate their saved stack before
  changing either slot; regression coverage checks distinct components and
  exact sail removal after both the job and ship are reloaded.
  The hold also offers a take-only fittings page for an installed sail banner.
  At sea, the exact saved banner moves to the player's cursor or inventory
  in the same durable decision that clears the sail slot. The staff slot is
  independent; installation still requires dockyard work. The restart fixture
  verified that a paid fitting returned with its custom data intact.
  A loaded ship that becomes sunken during paid service can finish its
  existing job without becoming afloat; new service still excludes wrecks.
  This follows DockyardBlockEntity.java:215-221,570-574,743-756.
- [x] Audit `Cannonable`, `ShipCannon`, `CannonAmmoSelection`, cannon packets,
  and projectile subclasses. Independent fuse/reload, mount geometry, damage,
  trajectory and gunner reservation are implemented.
- [x] Wire companion Space firing to live hold-then-shooter ammunition and powder
  debit. Persist port/starboard and per-mount aim, with an independent gunner
  shot and occupied-mount exclusion for the helm.
- [ ] Finish cannon controls, ground-cannon movement and native impacts.
  The mounted aim lease captures mouse deltas and wheel direction from
  the current advertised binding. Ship gunners keep their selected side
  and traverse, ground gunners use damped aim, and the wheel cycles through
  available ammunition. Aim shows the fixed camera and viewer-only arcs
  using selected ammunition, powder and muzzle geometry. The nearby preview
  uses the release's dry flight path. Ground cannons support solid blocks
  and rail, mounted driving and aiming, a one-slot durable inventory,
  preference-aware ignition and the shared shell impacts. A second rider can
  board the barrel, and nearby eligible mobs load there automatically. Barrel
  riders launch from the muzzle without spending a ball, at three times the
  normal shot speed. Players use the native 40-tick spin pose. Configured NPC
  helmsmen can aim with their look and fire via a submitted jump bit, paying
  from the hold.
  Ground cannon destruction now persists removal intent, releases riders
  safely, and journals the exact single-slot inventory to the durable drop
  archive with actor removal. Creative crouch discard suppresses drops unless
  the hit was lethal, as in the release. The driver uses native floor-search
  dismounts, and automatic barrel loading respects native push/team exclusions.
  The carriage applies its released 0.04 gravity each tick and attempts a
  collision-checked one-block step when grounded. Barrel entry uses the
  native pushable predicate, including eligible nonliving entities, and
  excludes minecarts. The mounted ammo picker uses live hold and player
  counts, shows only available rounds (or a red zero), and leases the display
  to the current driver or gunner. An empty picker does not capture scrolling.
  Shells dispatch native block impacts and projectile-land game events. The
  Ground cannon operators can take the empty barrel seat with the released F
  action, and a double aim press starts the 6-degree-per-tick return toward
  carriage heading. The companion reads the current Use and Jump bindings
  for aiming and firing, so vanilla rebindings apply. Held items with a use
  animation get priority. The server offers Use capture to the authorized
  helm, gunner or cannon driver before the aim press. The offer expires and
  is tied to the mounted entity ID and UUID.
  The Recruits captain branch uses the shared ship operator service for helm
  identification and controller-authorized sail changes, with native actor
  input frames for the rudder. Its broadside service ignites from the
  captain's requested aim, escrows round and powder from the hold, and keeps
  the NPC owner and aim through the fuse. Cross-mod runtime is pending.
  The server ground-cannon fixture checks a target's native pulse with a copper
  bulb as a latch. The Java fixture verifies the aim mesh lifecycle and Space
  firing with a durable ammo debit.
- [x] Audit `Ship`, `SailDamage` and `Shieldable`. Hull/sail damage, shield
  mitigation, wreck state, sinking lifetime and drops are implemented.
- [x] Port hand hull repair (iron nugget and planks) and sail patching (string and
  iron nugget), with their separate caps and 5–9 point rolls.
- [ ] Complete struck-part damage and dockyard repair. Verify exact wreck
  interactions and shield returns.
  Paid repairs and shield returns are implemented above. Native multipart
  regions are published and ordinary attacks with a struck region route
  mast damage to canvas. Controlled cannon sweeps retain their exact region.
  Native projectile hit cues consult the merged damage-type projectile tag,
  including datapack additions and replacements.
  Native attack and wreck interaction scenarios remain to be verified.
- [x] Audit `ShipItems`, Fabric item registration and release recipe data.
  All 77 ship kits, eight materials/weapons/ammo items, dockyard and nine
  crafting recipes are registered. Seven ship construction recipes are quoted.
- [x] Implement paid recipe execution, recipe reload, loot and cross-mod ingredients.
  Construction reads the active merged datapack's dockyard recipes, caches
  them by resource generation, and falls back per hull to release costs if
  the file is missing or invalid. Item and tag ingredients are resolved
  against the live inventory, including cross-mod item IDs. Overlapping tag
  rows cannot double-charge the same stack. A paid job retains its original
  timer across recipe reloads. Construction quotes and build buttons now
  sort by the live recipe's wood and iron value, including item tag membership.
  Add-ons can register dockyard hulls through
  data/<namespace>/smallships_hulls/<path>.json. Provide a base_hull such as
  smallships:galley and a fallback_recipe with build_time and ingredients.
  A datapack can override the recipe at data/<namespace>/dockyard_recipes/<path>.json.
  The yard sorts all hulls by price and checks each full ID against its
  whitelist. The paid job and finished actor retain the full add-on ID
  across reloads. Add-ons may supply independent hull and mast geometry and a
  carrier width. A native add-on factory can supply the same geometry for a
  selected wood. The yard previews and revalidates that footprint and saves
  the validated geometry before charging materials. The add-on site check
  uses the full hull and mast volume for terrain clearance. Collision, boarding,
  ram mass, mast damage and dockyard reach use the saved geometry. The
  chosen base hull still supplies movement, cargo, seats and gun mounts.
  The datapack and native factory both passed paid construction and restart
  checks with independent geometry.
  The dockyard has its block loot. The 26.3 datapack includes the four released
  kit family tags, the aggregate ship tag, and the gunpowder and iron-ingot
  recipe unlocks. Membership follows the release's nine overworld woods per
  tagged family. Recipe book and tag visibility still need a live check.
- [x] Audit `SmallShipsConfig` and client state. Core sailing, wind, damage and
  dockyard quote settings are present. Stock displays and optional licensed
  local rigs carry hull/sail appearances, with stock audio/particle fallbacks.
- [ ] Finish reverse speed, hull health and hold capacity overrides, collision,
  upgrade effects, entity lists, remaining wind/vanilla-boat settings, the
  companion wind HUD, exact cannon aim controls, rig animation, shields, and banner rendering.
  Server configuration reload now validates a full snapshot before publishing.
  Hull max health and the three persisted upgrade flags affect attributes;
  changing the maximum preserves accumulated damage. The released reverse
  speed attribute is accepted, but the reference uses a fixed manoeuvring gear.
  Dockyard buildable hull restrictions now govern both the menu and the
  server-side debit. Hold capacity is reloadable (up to 432 slots, at most
  30 equal pages, to fit the host transaction limit). Legacy pages migrate
  atomically, preserving slot order; a shrink waits for occupied overflow
  slots to be emptied. Stale menus reject writes after a resize. Cargo
  speed penalty and optional visual rig's cargo stage include every page.
  Remaining release settings are accepted and validated. The reference
  does not read windMaxSpeedInfluence or use the legacy paddling modifier
  for propulsion; actual oar factors are hull-specific. Cruising collision
  pushes living targets and applies the configured forward-only damage,
  excluding crew and respecting team and player damage rules.
  Cruising knockback inherits the resolved hull displacement (including vertical
  and lateral motion), as in the release's addition to ship movement.
  Non-player helm policy accepts an externally mounted, configured NPC in the actual
  helm seat and reads its host-submitted control frame. Disallowed riders are
  removed, including the release's known vanilla WaterAnimal types, and other
  passenger seats never acquire control. The policy uses registered mob IDs
  where available. Without a controlling player, living non-player entities
  overlapping the carrier or hull (excluding masts) can board vacant seats;
  configured NPC drivers may take the helm. New automatic and explicit
  boarding compare rider width with the released carrier width (1 or 3.5
  blocks), not the multipart hull width, as required by Ship.java:713.
  Automatic boarding filters the host's push-ignored entities. Add-ons can
  opt their aquatic mobs into the native water-animal exclusion and flee
  behavior through the reloadable `smallships:water_animals` entity type tag.
  Native pre-mount admission checks the carrier width, mount blacklist,
  water-animal tag, dockyard lock, helm eligibility and reserved gun seats.
  Boarding and cruising collisions honor the native scoreboard push rules.
  The host sends the configured vanilla boat factor to the controlling
  companion, which scales the native oar acceleration. The short boat-identity
  lease expires after dismount or disabling slowdown. Real-client speed
  measurements remain pending. The companion's mounted HUD shows wind
  strength, compass direction and its relation to the bow. Cannon aim takes
  priority. Older hosts use the action bar.
  Onboard companion clients receive directional wind streaks at the released
  strength-dependent rate, speed, and spawn radius. The pack uses an
  independently made streak sprite. Staff flags bend with wind and rain, and
  the sail overlay exposes one cloth row per reefing stage. The companion's
  131 existing tests and two new cloth tests passed. Real-client presentation
  and licensed hull and sail visuals still need checks.
- [ ] Verify fresh artifacts with the affected ship scenarios and companion
  client checks. Unit, scenario, restart and client evidence are tracked
  separately.

## Follow-up acceptance

1. Verify contextual terrain collision on slabs and in an existing overlap.
   Verify alternate dismount poses and locked or towed water drift.
2. Exercise construction and multi-step fitting refunds across restart.
   Wreck expiry, breaking up a wreck and creative hull discard now persist
   removal intent. The host journals hull removal together with the matching
   dockyard claim and exact held cargo and cannon outputs in a save-global
   archive. Replaced staff banners use the same durable output archive.
   Each output batch is published together with its retirement from the
   archive. A rejected decision leaves the hull and its cargo available
   for retry. Existing dockyard removal records still load. A focused fixture
   covers an exact component-bearing hold larger than one native drop batch,
   claim preservation, stale payload rejection and creative discard.
   `tests/scenarios/w1-small-ships-wreck-crash.txt` adds the live rollback,
   replay and double-restart checks. Its execution remains pending.
3. Exercise Recruits captain route orders and broadside fire with both mods.
   Recruits needs its pending native mob transaction and replacement support
   before this runs on the same server.
   Verify the hold debit, fuse owner and aim, gunner priority, barrel entry,
   and the ground carriage's return to neutral. Test wheel selection and
   Use and Jump rebindings in the companion.
4. Verify native mast and hull hit routing, wreck discard and shield return
   in a live world.
5. Five item tag definitions match the pinned JAR after JSON decoding, and
   both recipe unlocks match its triggers, requirements and rewards. The live
   merged-datapack assertions are in `tests/scenarios/w1-small-ships-datapack.txt`.
   Paid add-on hull construction has the earlier evidence below.
6. Verify cabin and canvas presentation, stock boat slowdown, private wind
   particles and fitting anchors. The release pack uses the original hull and
   sail textures and source geometry, including hull-specific patterned cloth.
   The stock pack sends the same ship camera profile as the optional release rig, including the 5–20
   zoom range and helm-only perspective change. This needs a live client check.
7. Rebuild the integrated pack, record artifact hashes, and run the relevant
   bot and Java scenarios against that pack. Earlier results below belong to
   their recorded artifacts.

## Round 3 verification

- The merged SDK passed 168 Rust unit tests and the lifetime compile-fail
  doctest. Small Ships passed 186 unit tests with both optional asset features
  enabled, including the 108-stack wreck recovery fixture. Both crates passed
  strict Clippy on their test targets using the pinned compiler and cached
  dependencies in separate output directories.
- The companion suite passed 131 tests. Both new patterned cloth tests also
  passed in a focused Gradle run. The synthetic rig converter's three tests,
  the ABI index, the root formatting check and the scenario runner's
  acknowledgement self-test passed.
- The SHA-512 of the local JAR matched Modrinth EVC4lV4p. The optional asset
  importer reads model source only from the corresponding release commit.
  Round 3 used synthetic model data and stock banner textures. See the
  release asset pack below for validation with the authorized original files.
- A fresh integrated server and the new live wreck and datapack scenarios
  remain unverified. The recorded prior runtime results apply to their own
  artifacts. Recruits' mob-hand transaction has its own owner.

In a Java 26.3 client, fit a multicolor staff banner and sail banner on each
hull. Watch the staff flag in calm weather and rain, and reef the sail through
all four stages. Check that the patterns stay linked across the strip seams
and that each back face reads correctly. Aim a cannon from the helm and check
that the cannon status replaces the wind HUD until aim ends. With an authorized
rig pack, check hull and sail appearance for all seven hulls and compare the
canvas, banner and shield positions with the source release.

## Follow-up build verification

- Merge `9af86f68f` preserves the effects ABI offsets from main `6e7a2f02c`
  and appends the Small Ships fields after them. Strict SDK and Small Ships
  Clippy, 346 Rust unit tests, the SDK compile-fail doctest, and companion
  tests passed. The rebuilt package is 825,011 bytes. SHA-256
  `CE81213A89923A4202A0C61E9E94FC10CAD659048618D8FA65C37CC8C31F32EB`.
- Engine `265dd797a` built the integrated development pack. The server
  SHA-256 is
  `83A43047FCD9198EC7B42B88F9AB8DB954A5934759E31C93AC58D022B5C4EC72`.
  The ram and ground cannon scenarios both passed on this pair of artifacts.
  See `run/m-ships-2-ram-abi/scenario.log` and
  `run/m-ships-2-cannon-abi/scenario.log`.
- The Java wind fixture passed all 19 steps on the same final package and
  server. A mounted companion client received and instantiated the
  `smallships:wind_line` particle from the accepted resource pack. See
  `target/client-runs/small-ships-wind-abi.json`.
- Integrated tree `f6704b160` passed strict Clippy
  with all SDK and Small Ships targets and features, 159 SDK tests, 187
  Small Ships tests, the SDK compile-fail doctest, and 119 companion
  tests. The ABI index is current.
- Small Ships `1fd2ea132` passed strict Clippy and all 187 unit tests again
  after the shared actor admission fix for ground cannons. Its package
  `target/mods/small-ships.mmc` is 825,008 bytes. SHA-256
  `22D4F9D07F326C76776BB39B02588D94DA99C08503010C5E7E2DB1BB1DEF8713`.
  ZIP integrity, wind and camera assets, and the embedded DLL's match to
  the Cargo output were checked.
- Engine `c389221da` built the integrated development pack. The server
  SHA-256 is
  `D93BFE34D626C6A5DD3CDAF548AE7A033C259E344C5EDAA83249F29941DE03EC`.
- The final pack rejected a forced cod mount while entity ticks were frozen,
  accepted the player's helm mount, clipped the galley at `z = 1033.4`, and
  let it reverse. The ground cannon retained its inventory across restart,
  let the bot board and consumed one shot that lit the target's copper bulb.
  See `run/m-ships-2-terrain-final/scenario.log` and
  `run/m-ships-2-ground-cannon-final/scenario.log`.
- The exposed rain probe let flowing lava damage the galley and set it
  adrift, then drained the lava and switched on rain. The saved actor had
  59 HP and no residual fire timer after the check. A second run under a
  solid roof retained 277 fire ticks. See `run/m-ships-2-rain-probe/scenario.log`,
  `run/m-ships-2-rain-cover-probe/scenario.log` and their saved entity regions.
- On the pre-merge pack, the ram scenario moved the unoccupied cog from
  `z = 1044.2576` to `z = 1044.9734` on the first reported shove. Its saved
  hull damage was 41.8204, while the galley saved with zero hull damage.
  See `run/m-ships-2-ram-probe/scenario.log` and its saved entity region.
- Engine `2ab4ab2f4` and Small Ships package
  `1FE8C7B9C0712261EF6DDF77576E95B0C37B78229200E1AFA5A018159C24F76C`
  passed the fence and reverse scenario at `run/m-ships-2-terrain-r4/scenario.log`,
  the water, lava drift and sinking scenario at `run/m-ships-2-immersion-r3/scenario.log`,
  and the paid cannon crash and recovery scenario at
  `run/m-ships-2-dockyard-crash-r2/scenario.log`.
- Recruits `fa638e256` built with its branch's SDK and the same owner-scoped
  Small Ships service names. Both captain steering and broadside-selection
  tests passed. That two-mod boot probe used the earlier Small Ships host.
  Both ports now require the shared `moddedmc:mob_hand_transaction` v1 table
  with the appended entity-use operation. Small Ships uses it for hull repair,
  banners, name tags and ground cannon supplies.
- The Java cannon fixture passed all 28 steps on Small Ships `1fd2ea132`
  and engine `c389221da`. Use admitted the private trajectory mesh and
  releasing Use removed it. Jump spent exactly one round. The framebuffer
  capture showed the stock cannon barrel and center crosshair. See
  `target/small-ships-client-baseline/report.json`.
- Implementation `6daefbc5c` and engine `2ab4ab2f4` passed the offline
  host check. Strict Clippy passed for the SDK and Small Ships, with 159 SDK
  and 187 Small Ships unit tests passing. Companion Gradle tests passed,
  including the mounted-use offer decoder.
- Package `target/mods/small-ships.mmc`, 812,204 bytes, SHA-256
  `DDFC73A52E2AF0F774664B0CECF04F4057ED6E2EB512664CECC59A0F6AD4CBAB`.
  ZIP integrity, the wind sprite and definitions, and the release tags and
  recipe metadata were checked. This is build evidence.

## December 6 verification

- Small Ships implementation `b856eb0dd` passed strict Clippy and 184 unit
  tests using the cached dependencies. The SDK passed strict Clippy and 158
  unit tests. The host suite passed 304 tests with 19 ignored, including the
  actor record check with a preserved pig passenger and the native vehicle
  launch check. Pumpkin is pinned at `b03dd02ad`.
- The companion compiled and `MountedViewTest` passed. The Java 26.3 fixture
  passed with player saving enabled. It confirmed the trajectory mesh while
  aiming, its removal on release, and exactly one round consumed by the
  default Space binding. The capture showed the stock barrel and crosshair.
  Report under `target/client-runs/416b248c07dfbb64017dbb52652f92e0/run-000001a24c44f0d1-de64f960ff5d4f1f841a8c36418d1254`.
- The live datapack hull, native factory, ground cannon and cargo crash runs
  passed with Small Ships `35e615a58`, package SHA-256
  `B006470C0EB5B385A02E85F92E227E9060927C905174AF629886D71987E27F0E`.
  The native factory fixture uses a separate locally built add-on DLL.
  Logs are in `run/m-ships-addon-03`, `run/m-ships-factory-04`,
  `run/m-ships-ground-cannon-04` and `run/m-ships-cargo-crash-05`.
  The integrated server binary SHA-256 is
  `1753783482BC0B9E63E4BADA051E13328F3E0E2A4D940704190DD95D4D82F851`.
- The immersion and current scenario passed with `b856eb0dd`. The galley
  settled below the still-water surface, reached the dry floor after draining,
  held position in flowing water, and moved east in flowing lava while staying
  on the floor. Log `run/m-ships-current-04/scenario.log`, package SHA-256
  `6D9E1D0AED811AE03B504F5FE72405CE959644C5B1307B8431A1AA8004E9ED5C`.
- The field-repair scenario passed on the same artifact. A player with only
  iron nuggets spent nothing. With both materials, patching a damaged galley
  consumed exactly one nugget and one oak plank. Log
  `run/m-ships-hand-repair-02/scenario.log`.
- The dockyard scenario passed on the same artifact. Quotes counted the
  selected wood in main inventory, site previews rejected obstructed water,
  replacing the yard invalidated old actions, and paid cannon installation
  and removal completed after the timed work. Log
  `run/m-ships-dockyard-02/scenario.log`.
- The sail-banner scenario passed on the same artifact. After paid fitting
  and restart, the ship returned exactly one banner with its custom data,
  leaving the fittings slot empty. Log `run/m-ships-sail-banner-01/scenario.log`.
- The two-player seat scenario passed on the same artifact. The passenger
  could not fire before or after the captain dismounted. Explicit reboarding
  assigned the vacant helm and one shot consumed exactly one round. Log
  `run/m-ships-seats-02/scenario.log`.
  With the same package, `run/m-ships-cargo-crash-07/scenario.log` passed all
  three crash boundaries, mount and conservation assertions. Its initial
  bot hotbar stand-in observation raced the inventory packet.

Hand repairs follow `Ship.java:1263-1335` and `SailDamage.java:143-183`.
Hull repair stops at 66% health and sail patching stops at 33% canvas.
A repaired wreck stays a wreck. The actor's next tick commits the two
physical survival slots and the updated hull together via the existing
actor transaction, after the held-stack callback returns. The commit rejects
changed payment stacks, a changed player identity or mode, a distant player
and dockyard work. Creative requires the same materials but spends neither.
The repair regression passed with 117 existing crate tests and strict Clippy.

Companion firing commits the exact ship cargo pages, changed player slots
and pending gun charges together. Preferred ammunition is searched across
both inventories before fallback. One powder per new charge raises projectile
speed by 50%. Space triggers the current broadside for a helm and the assigned
carriage for a gunner. Press or hold C to update the release's saved bounded
angle and traverse from companion look, and select a cannon round in the
hotbar to prefer that type. These are stock-look and hotbar substitutes for
captured mouse motion and scroll selection. Discharge uses the latest saved
mount or broadside aim. The prior held-item firing path remains available to
stock clients. Strict Clippy and all 120 unit tests passed.

## Initial vertical slice (historical)

The hold menu requires the actor transaction interface and the managed-menu
preimage extension. Every write now compares the menu's original slots to
the current persisted page, then commits against that exact actor record
and UUID. An external edit, malformed saved page or stale menu fails without
publishing the replacement. On the current host this carries the managed
player inventory and cursor checkpoint into the same actor transfer decision.

* Register ship kits for seven hull families and eleven released wood variants.
* Source default hull health, speed/turn conversions, acceleration, oar fractions,
  sail-stage delay, seat counts, and cannon capacities.
* Water-directed kit placement with loaded-cell checks and consumption only on
  successful native actor creation. Hull state persists on the actor.
* Stock-client boarding, persistent helm UUID (never automatically promoted
  from passenger order), companion sail action (R by default) to toggle sail,
  forward/back to adjust propulsion, left/right to steer. A guest can take a
  vacant helm by deliberately boarding again.
* Temporary cannon installation using the held cannon while at the helm;
  occupied slots alternate starboard and port in release order. The helm's
  held ammunition lights all ready guns on the aimed side, limited by the
  held count. A round is committed per gun, with a 10–19 game tick fuse
  and independent 75-tick reload after discharge. Legacy shared deadlines
  migrate to every previously installed slot. Pending rounds and deadlines
  persist; a missing shooter or failed spawn retains the charge for retry
  without another inventory debit. `ShipCannon.java:68-79` and
  `Cannon.java:133-148` refresh orientation before discharge; the port uses
  the current stock look of the still-authorized shooter for the committed
  mount, falling back to the ignition aim if unavailable. Exact shared and
  per-gun aim packets remain outstanding; CI and live verification are pending.
  Solid, chained and grape ammunition fire from the release's mount and
  barrel geometry. Swept living impacts use the release's damage
  (37.5, 25, 15 per pellet respectively), speeds (2.6, 1.95, 1.56),
  drag (0.99), gravity (0.06) and reload time (75 ticks). Grape fires six
  pellets with wider spread on the five secondary pellets. The pellets expire
  after 42 movement ticks; water reduces downward acceleration by 0.05.
  Solid/chain shots expire from age 202 only in water, or when past that
  age and no loaded collision cell is available.
* Mounted cannons reduce maximum speed by 2.5% each, except on galleons.
* Sneak-use or use a full ship to open its persistent cargo. All seven hull
  capacities use equal pages of at most 54 slots; multi-page holds use the
  stock menu chooser. Managed inventory commits preserve stack components
  and reject stale UUIDs, out-of-range players, and failed actor NBT writes.
  Destructive removal drops cargo only with entity drops enabled; ordinary
  unload does not. Hold fullness
  reduces speed by up to 10%, with the released dhow exemption.
* Four stock block displays reconstruct the hull after load.

## Gaps at the initial vertical slice (historical)

This is a starter slice, not a full port. Live scenarios must be run by the
coordinator. Stable actor seats enforce living rider admission, carry the helmsman and mobs with the hull, clamp rider yaw, and look for a floor under each station before using its configured fallback. Nearby eligible mobs use hull-contact boarding; mount blacklist and driver-entity settings are configurable. NPC steering input, alternate dismount poses and live parity verification remain pending.
Player-held leads use native connections, saved UUIDs and upstream slack/pull/snap thresholds. Lead and empty-main-hand fence clicks share the server-validated use ray and transfer eligible native mobs explicitly. Knot unload versus removal detection and native vessel velocity/buoyancy integration still need work.
Controlled cannon sweeps now identify ship hull and mast regions. Optional
companion hull models are described below. Hull dimensions
and sampled collision are approximations, water-only placement omits vanilla
land launch and full buoyancy; wind, biome speed penalties, automatic
mob boarding, exact seat and dismount behavior, companion gunner controls,
hold-first ammo selection, hull/mast-specific ammo impacts, full block-impact parity, fine-grain powder,
ground cannons, sail banners, heraldry rendering, sails/hull repair,
leashing, ship upgrades, dockyard jobs, dockyard ship construction, loot,
sounds and animations remain.
The release mounts cannons through dockyard work; the initial field installation
shortcut has been removed. Sail dyeing now uses the held-stack
actor interaction; field shields and staff banners now have separate parity slices.
Hull damage, cannon mast damage, sinking and wreck drops are implemented. Native ordinary multipart damage now routes a struck mast to remaining canvas when sail damage is enabled, otherwise to the hull; own crew is rejected. Region-aware ABI and engine dependency are implemented; compilation, focused test execution, and live verification of this new path are pending. Sinking pose animations remain pending.

## December 1 static verification slice

Release evidence: `Cannonable.java:49-96,188-233` defines slot occupancy,
alternating hull slot layouts and driver volleys; `ShipCannon.java:68-109,123-157,205-215`
defines broadside direction, mount origin and one round per ignition;
`Cannon.java:158-192` sets fuse and reload; `CannonGeometry.java:19-38,64-100`
defines scale and muzzle. The six armed hull classes supply the mount pairs
and heights. Ammo, hull and seat scenarios aim at the installed right gun;
ammo also asserts an empty broadside consumes nothing, two ready right guns
consume exactly two rounds, and the left gun can fire during right reload.
Rust formatting and scenario syntax only this wave; build/live evidence pending.

Multiplayer blocker: the host's `start_riding` in `engine/moddedmc-host/src/entities.rs`
passes `force` through its preliminary checks but calls Pumpkin's non-forced
`add_passenger`. Pumpkin's `EntityBase::max_passengers` defaults to one and
the Interaction carrier has no override. The generic forced-passenger path
must be honored, or carrier capacity made explicit; the mod still enforces
its own hull capacity. The seat scenario checks both real bots are mounted
before testing the guest's lack of implicit helm authority. Static trace
only; fresh multiplayer reproduction requires the coordinator's runtime wave.

The charge is saved before the held-stack callback shrinks ammunition, as
with prior field installation. That is not a crash-atomic cross-inventory
transaction; the block-entity player transaction interface does not cover
native actors. A committed charge remains pending until the original shooter
UUID resolves in the ship's world, including after restart. Full gunner
seat assignments and docking remain incomplete.

Cargo source evidence: `ContainerShip.java:132-139,232-300,356-360,415-418`
and the default hull capacities in `SmallShipsConfig.java`; `DhowEntity.java:46`
exempts the dhow from the hold speed modifier. Stock pages use the existing
managed inventory interface rather than the upstream custom paging UI.
`w1-small-ships-cargo.txt` deposits seven diamonds into a galley hold,
restarts, then recovers the exact count. Multi-page selection, concurrent
viewers, destruction drops and speed remain pending live validation.
The host caps each named actor NBT value at 64 KiB; an oversized page write
rejects the transaction, and no player items should be lost. Destructive
removal drops through the host's ordinary item spawn path (spawn failure
cannot be retried once the actor is destroyed).

Dockyard and ammunition follow-up: `DockyardBlockEntity.java:205-273`
selects the nearest eligible hull within a 16-block expanded area;
`390-611,678-759,807-852,929+` covers debiting, timed work, applying
upgrades/repairs and restoring jobs. `Ship.java:1017-1044,1532-1543`
uses a position-scoped service claim refreshed every second and expiring
after 40 ticks, not permanent player ownership. `Ship.java:414-420,723-735,1196-1198`
also disables boarding and interaction during work. The port now registers
the dockyard and reads a ship-side service reservation; job issuance and
completion remain disabled. Do not substitute permanent player ownership
for that claim.

The existing `player_transactions.rs:16-43` can reserve items against a
custom block-entity preimage but cannot update a native ship actor in the
same transaction. `inventory_menu.rs:391-430` supports replacing one live
hold page with its backing NBT write, not a transaction spanning several
pages, held ammunition and cannon state. A complete dockyard needs a
persisted reservation/job identifier and idempotent actor completion
(including expired claims, missing targets and refund recovery); hold-first
ammo needs a comparable reservation or a generic multi-record transaction.
These are unresolved implementation and verification tasks, not evidence
that the existing temporary held-item cannon route has dockyard parity.

No ABI fields or engine changes in this slice.

Explicit mount identities: the release's `Cannonable.java:49-64,188-233`
stores occupied carriage indices independently of the cannon count. Saved
guns now retain those indices across reload, including sparse slots, and
broadside selection and muzzle position use the actual mount. Existing
contiguous gun records and older shared deadlines migrate in slot order.
Duplicate, mixed legacy/explicit or out-of-range slot records reject ignition
and installation; malformed NBT is not replaced by a new empty cannon record.
The held-item shortcut still installs the first vacant slot. No dockyard
debit/removal/refund is enabled by this state change. Added sparse-slot,
legacy migration and invalid-slot regression cases; execution pending.

Fabric `ModItemsImpl.java:73-77` sets the cannon stack limit to one and
all three ammunition limits to 16. The existing item-defaults interface
now supplies these components while preserving the vanilla carrier models.
The ammo and hull fixtures install single cannons one at a time and retain
the exact-count assertions for rejected installation and broadside use.
Native inventory merge and wire component acceptance remain runtime pending.

Dockyard discovery uses the release's non-mast hull-part dimensions
(`ShipPartEntity.java:133-138,687-706` and the seven hull entity classes),
rather than distance to the stock interaction carrier's center. The stock
barrel-backed dockyard has four horizontal facings and wood hardness 3.5
(`DockyardBlock.java:34-50,84-93`, Fabric `ModBlocksImpl.java:24-29`).
Using it reports the nearest eligible hull and cannon occupancy; opening
an idle yard never claims or changes the ship. The bounded host entity
query can omit candidates in a very crowded area. The stock dialog and
action bar stand in for the upstream GUI; ship construction is absent.

An actor-side reservation record holds dimension, yard position, nonzero
job identity and last refresh tick. A 40-tick expiry follows the source's
exclusive service claim; malformed records and unavailable clocks fail
closed. Active claims prevent new boarding, helm input, cannon ignition
and cargo opening/commits; an already committed charge is not discarded.
There is deliberately no producer or refresher for the record until
durable job admission, completion and refunds can be coordinated. Expiry
alone proves neither completion nor eligibility for a refund. Added
reservation/geometry unit fixtures and launch-scenario idle discovery,
two-yard selection, reload and subsequent boarding assertions. All
execution, including registration and wire acceptance, remains pending.

### Read-only dockyard navigation and quotes

`DockyardBlockEntity.java:188-273` selects the nearest eligible hull on
opening, searches afresh on previous/next, wraps, and resets to nearest
if the selected UUID vanished. The stock dialog now implements those
rules per viewer; a same-yard active service reservation pins selection.
Navigation rechecks dimension, range, loaded dockyard block and its
process-local block entity incarnation. No selection or job state is
written. The 8-block callback range is a conservative stock-menu guard,
not the upstream GUI's exact container validity rule.

`DockyardBlockEntity.java:444-452,551,624-672`, `ShipUpgrade.java:21-59,
120-150`, each hull's upgrade cost table and `SmallShipsConfig.java:335-360`
provide the read-only preview: occupied/empty carriage indices, one cannon
to mount or return per removal and 200 ticks of work, default upgrade
material costs and effects (including the actual configured 10% cotton
speed bonus rather than the stale 25% enum comment), and base hull repair
cost/time from missing HP. Wood and HP are cached from validated loaded
actor state; the current port does not yet mutate health. Sail damage,
installed-upgrade state, affordability, creative timing and recipe/config
overrides are not implemented by these quotes. All paid actions remain
disabled. Unit fixtures exercise selection wrap, missing selection,
reservation pinning and repair rounding; the dockyard scenario covers
two real hulls, fresh candidate search, replaced-yard rejection and no
item debit. Existing launch fixture closes the new stock dialog.
All runtime acceptance remains pending.

### Helm acceptance

The release's `Ship.java:712-740,759-770,1464-1483,1514-1524` and
`Seatable.java:93-134` tie helm authority to a real assigned passenger.
Missing seat state is vacant; malformed seat state, unresolved passengers
while validating an occupied helm and failed stale-assignment writes now
reject new authority rather than clearing it optimistically. An already
mounted requester must appear in the passenger list, and an inconsistent
vehicle/passenger pair cannot board again. The regression fixture adds
an explicit guest interaction with an occupied helm before checking that
no ammunition was spent. Fixed seat click geometry, empty-hand seat
switching and non-player boarding still require host support.

### Ammunition eligibility and planning

`CannonAmmoSelection.java:51-114` and `Cannonable.java:280-308,376-386`
resolve the preferred type across both sources before trying any other
type, taking the first eligible slot in hold order, then shooter order
on each pass. The pure round planner retains those slot identities and
decrements only a copy of the supplied counts, so later guns cannot plan
against the same last round. It is not a reservation or debit. The stock
held-item path supplies only its borrowed stack, uses its item type as
the preference, and plans for the selected side's ready mounts only.
No other inventory source is admitted to ignition yet. The fixture adds
a one-round shortage with two ready starboard guns; unit cases cover
preference before fallback, depletion, empty slots and ready mount limits.
The dockyard's read-only Ammo preview now samples the selected hull's
persisted hold pages in slot order and the viewer's main inventory slots
0–35 (the release's `PlayerInventory.items`). It uses saved custom IDs and
counts, not vanilla carrier IDs, and simulates each preference independently
for each ready broadside. The viewer is a hypothetical shooter, not granted
helm authority. The preview uses fresh yard/ship identity and rejects a
working ship. Sequential slot and page reads are advisory, not a coherent
transaction snapshot; concurrent edits can invalidate them. The cargo
fixture exercises persisted hold ammo, player ammo, exclusion of offhand,
and exact conservation across preview and recovery.

`ShipCannon.java:123-157`, `Cannon.java:158-192`, and
`Cannonable.java:155-184` gate ignition on reload/fuze and bound aim.
Malformed saved charges (invalid type, owner, deadline or aim) are retained
but cannot fire; invalid clock/aim/owner inputs cannot create a new charge.
Discharge rechecks the resolved player's exact UUID and finite hull pose.
This does not establish a durable ammo debit or a crash-safe refund.
Per-shooter preference input, powder consumption and durable cross-record
admission remain outstanding.
All new fixtures are authored but not executed in the static-only wave.

### Content registration and configuration audit

Fabric `ModItemsImpl.java:73-83` registers eight non-block items plus the
dockyard. The missing powder and three upgrade materials now have their
released stack limits (64 for powder, one each for upgrades) and inert
vanilla item carriers. The existing 77 ship kits use single-stack boat
carriers, matching `ShipItems.java:69-74`. Nine ordinary crafting recipes
reproduce the released ingredient layouts and output counts via the
existing datapack loader; chain shot uses the target's renamed iron_chain
item and cannon construction retains the logs tag. Regression fixtures
check material counts, registered outputs and stack limits. The seven
separate dockyard construction recipes require paid job admission and are
not exposed as ordinary crafting recipes. Powder and upgrade materials
can be crafted but have no new use or debit behavior yet.

`SmallShipsConfig.java:239-243,297-315,331-360` defaults to a mob mount
blacklist, recruits captains as permitted non-player drivers, all registered
ship types eligible for construction, and enabled upgrades. The existing
player-only boarding path does not admit blacklisted mobs or other
non-player drivers; no claim of mob boarding or configurable policy
parity is made. Existing quotes use the release defaults. Config file
overrides, dockyard construction and authoritative affordability remain
outstanding. Verify registration, tag matching, crafting and custom
ingredient identity on the coordinator's fresh artifact.

### Default construction quotes and work eligibility

The seven released `data/smallships/dockyard_recipes/*.json` recipes are
quoted in a separate read-only dialog, including material counts, iron
units and default duration. `DockyardRecipe.java:123-145,185-212,235-247,
288-295` narrows the planks tag to the selected wood, checks only main
inventory, and restricts Nether wood selection to matching planks in
survival (all woods in creative). `DockyardBlockEntity.java:283-377`
uses zero work ticks and no material cost in creative. Quotes read
canonical item identities and counts from slots 0–35 and compare
each recipe independently. These sequential reads are advisory, not
an atomic affordability check. No water-site check, datapack override,
debit, reservation issuance or construction completion is enabled.

Construction is accessible even without a nearby hull. Every navigation
action rechecks the yard incarnation, dimension and range. A discovered
active same-yard claim now locks navigation independently of whether
its cannon state can be quoted or its hull still intersects the search
area; stale ammo/construction clicks cannot bypass that lock. Discovery
is bounded and cannot prove a yard is idle when a ship is unloaded.
The release disables helm eligibility while working
(`Ship.java:723-771,1132-1158`) and furls uncrewed sails
(`Sailable.java:33-43`); existing tick input suppression and furling
match this within the port's motion approximation. Existing paid-job
and multi-record debit prerequisites remain. Unit and dockyard scenario
fixtures are authored, pending coordinator execution.

### Loaded terrain site preview

The construction dialog exposes a separate water-site inspection for each
hull. Pinned `WaterSpawnFinder.java:73-149,182-195` supplies keel depth
(1 for most hulls, 2 for brigg, 3 for galleon), the outward square-ring
order (24 blocks horizontally, ±4 vertically), and three air blocks
above every column of the rotated non-mast hull footprint. The center
must also be a water surface. This uses the existing hull definitions,
loaded fluid IDs and loaded block-state reads, with a per-click budget
of 4096 cached column checks. Missing cells and budget exhaustion cannot
establish a negative result. The preview is advisory and only reports a
terrain candidate; it neither loads chunks nor changes blocks or items.

`WaterSpawnFinder.java:162-175` also requires hull-versus-hull/vanilla
boat clearance with a 0.5-block margin. The preview takes one bounded
snapshot of nearby entities, reconstructs observed Small Ships hull boxes
from UUID-verified live actors and uses vanilla boat/raft body boxes.
Known overlaps are skipped and counted; the search continues in release
ring order. The capped query and sequential poses cannot establish
complete occupancy, so the dialog remains explicitly advisory.
Final admission needs a complete occupancy
query and revalidation at both debit and completion; a terrain preview
does not reserve the location. Unit and scenario fixtures are authored
but not executed in this static-only wave.

### Launch and cannon audio

The launch, accepted ignition and three-ticks-before-ready reload cues now
use the vanilla sounds from ShipItem.java:102-103 and Cannon.java:153-154,
210-223. They follow successful placement or committed cannon state.
The optional local audio importer stages the six release sound events and all
22 Ogg variants, preserving streaming definitions and available subtitles.
No upstream asset is committed. Small Ships 2.0.2 is ARR; obtain permission
to use and serve the original audio before building an asset-enabled pack.
For the Fabric release JAR from Modrinth, from the repository root:

```powershell
python scripts/stage-small-ships-assets.py cache/smallships-2.0.2-fabric-1.20.1.jar target/small-ships-audio.zip --authorized
scripts/pack-mod.ps1 -Crate small-ships -AssetPack target/small-ships-audio.zip -ServerAssetCopies @{'assets/smallships/sounds.json'='data/smallships/client_audio/sounds'}
```

The server-side copy is an installation manifest, read once after datapacks
load. Keep it paired with the staged client assets; an ordinary pack retains
the stock cannon explosion. A complete manifest enables the original cannon
shot (volume 10, pitch 1) and the release sail move/pull cues on successful
state changes (Sailable.java:126-128). Hull and sail impact audio is staged
but still needs the corresponding combat and damage hooks. Launch and ammo
scenarios retain their stock fallback assertions; verify original cannon and
sail sound packets and audible playback with the authorized pack installed.
Damage overlays, banners, further animations, HUD, gunner and
ground cannon controls and wind particles remain outstanding. Live execution
is coordinator-owned.

For original inventory artwork, append `--item-art` to the importer command
and `-Features original-assets` to the pack command. This imports all 77
registered ship kit models and eight material models, together with their
referenced textures. The default build continues to register vanilla models;
the feature requires the staged artwork (missing files otherwise use the host's
placeholder).

### Release asset pack

Run this using the authorized Fabric 1.20.1 JAR and source checkout in the
repository's ignored cache. An isolated worktree finds the shared cache through
Git. Use `-ReleaseJar` and `-ReleaseSource` for other local paths.

```powershell
scripts/pack-small-ships-release.ps1
```

The wrapper stages the pinned Modrinth JAR (EVC4lV4p) and the model builders
from source commit `628cb82e`, then calls the normal packer with both asset
features. The output is `target/mods/small-ships.mmc`. The importer uses the JAR
bytes for 85 item models and their textures, 11 hull textures, 32 sail textures
and 22 sounds. The release defines entity meshes in Java model builders. The
importer converts the 14 hull and sail meshes to the companion's GeckoLib
format and preserves their nested part poses, texture mapping, and cargo and
sail stages. It also generates 14 cloth definitions for the staff and sail
banners. The companion applies the patterns from the fitted banner item to the
release's UV windows and picks the visible strips for the current reefing stage.

The server drives transient displays from position, yaw, wood, cargo fill and
sail state. Stock displays still work with the ordinary pack command. The release
path requires the matching companion and GeckoLib. The staging check compared
236 entries byte for byte to the release JAR and validated the references in all
14 rigs and 14 cloth definitions. The [real-client smoke scenario](../../tests/client/small-ships-release-art.txt)
covers the hull and fitted staff banner and awaits execution. Compare all
seven hulls and sail stages in a stock
26.3 client before recording visual parity. Rudder, cannon, paddle and wave
animation remain open.

The rig metadata publishes the mounted actor UUID and actual helm entity ID
through the generic version 1 mounted-camera profile. The companion validates
both mount IDs before applying the release camera behavior:
automatic third-person on taking the helm, restoration on leaving, centering
the third-person pivot horizontally on the ship, and scroll zoom within the
release's default 5–20 range. Collision clipping uses the adjusted zoom input.
The rebindable cannon aim action uses a separate short-lived mounted-view
lease. The helm sees the deck and the gunner looks along the selected
barrel. The mount and weapon angles still come from the server's live
aim checks. The release's raw mouse capture, trajectory preview and
client configuration remain outstanding. Live camera verification is
coordinator-owned.

### Companion sail key

ModGameOptions.java and KeyEvent.java bind sail toggling to R, independently
of the jump/fire key. The companion catalog now advertises the rebindable
`smallships:ship_sail` pressed action. The server resolves the rider's live
vehicle and UUID, verifies the passenger list and saved helm ownership, and
commits the state before playing audio. Holding R, releasing it, pressing it
as a guest or while unmounted, and pressing Space no longer toggle canvas.
The release's leash restriction requires the vessel-motion hook. Gunner and
helm firing with Space require the seat and atomic ammunition transaction
hooks; the temporary held-item cannon route remains until those are integrated.
The launch scenario sends the companion action instead of a jump packet.

### Wind and server configuration

WindManager.java:67-119 and Ship.java:942-1013 define the per-dimension
wind countdown, shortest-angle interpolation, weather strength floors and
head/side/tail profiles. The wind state is stored in save-global data keyed
by dimension, including unfinished transitions and the next change timer.
Sail propulsion is adjusted before the oar floor and hull speed cap.
The host's stock command tree supports the released wind info, setDirection
and setStrength syntax; all branches require operator level 2 because the
host exposes permission only at the command root. The original client HUD,
wind particles and synchronized wind state remain unavailable.

Optional config/small-ships/server.json accepts windEnable,
windChangeIntervalMin, windChangeIntervalMax, windTransitionTime (seconds),
windRainMinStrength, windStormMinStrength, shipGeneralSailCooldown (ticks)
and shipGeneralCannonDamage. Missing fields retain the release defaults;
invalid files log a warning and use defaults. Other upstream config fields,
including hull-specific modifiers and client options, remain outstanding.
The launch fixture sets a calm wind and waits for the actual command state;
unit tests cover weather floors, heading zones, oars, persisted transition
and validated configuration.

### Biome-dependent propulsion

Ship.java:836-878,1160-1185 and SmallShipsConfig.java:285-287,390-579
define the biome speed product and each hull's configurable affinity. The
port reads the native biome water RGB at the ship's truncated block
coordinates, including datapack colors, then applies the release's exact
cold/neutral/warm thresholds and percentage before wind and oars. Missing
loaded biome data gives no bonus or penalty. Server JSON accepts
`shipGeneralBiomeModifier` (0–500, default 20) and the seven
`shipModifier{Hull}Biome` enum settings (NONE, COLD, NEUTRAL, WARM).
State validation admits the maximum configured biome boost. Unit fixtures
cover both boundaries, all hull defaults, overrides and combined penalties;
coordinator runtime verification remains outstanding.

The released dockyard block loot table now returns the custom dockyard
item with the vanilla explosion-survival condition; runtime verification
of custom item resolution and explosion handling remains coordinator-owned.

### Cannon block impacts

`AbstractCannonBall.java:217-239` and `CannonBallItem.java:16-24` specify
a non-incendiary mob explosion on a dry terrain hit, at the pre-movement
projectile position, with solid/chain/grape destruction factors 1.5/1/0.5.
The port dispatches that explosion via the native host, preserving shooter
identity and mob-griefing rules. Server JSON accepts
`shipGeneralCannonDestruction` (0–100, default 1). Underwater and zero-power
hits discard without a blast. The host rejects powers above 64 and the
current water-cell query approximates vanilla immersion; those extremes and
the vanilla projectile block callback remain outstanding. Unit coverage
checks all three factors, the water gate and host power boundary. Root
formatting, all 45 crate tests and crate Clippy with warnings denied passed;
live impact and block destruction verification remains outstanding.

### Cannon friendly fire

`AbstractCannonBall.java:229-239,297-307` discards the projectile even
when its living owner and the victim are allied with friendly fire disabled.
Living impact damage now consults the host scoreboard admission query after
collision, then the effective PvP query for player victims; rejected hits
still consume the projectile. Unit fixtures cover allied mobs, allied
players, hostile mobs and permitted/disabled PvP. Hull and mast damage are
not covered by this living-target rule. Root formatting, all 46 crate
tests and strict crate Clippy passed; live team and PvP cases remain pending.

### Drakkar field shields

`DrakkarEntity.java:155-156` supplies five shield anchors per side;
`Shieldable.java:47-52,119-158` specifies first-free mounting, one held shield
per installation, creative exemption, saved item components and the damage
modifier. The actor-use hook accepts vanilla shields in either hand on an
afloat Drakkar outside dockyard work, preserving complete stack NBT and
rejecting full or malformed saved records. Hull damage uses
`shipGeneralShieldDamageReduction` (default 3% per shield, range -500 to 500;
`SmallShipsConfig.java:289-291`, `Shieldable.java:119-137`,
`Ship.java:2342`); mast damage is unchanged. Negative reductions amplify
damage; protection above 100% is capped at immunity to preserve the port's
nonnegative hull damage and wreck invariants instead of healing on impact.
Shield rendering, modded shield recognition, removal/refunds and dockyard work remain
outstanding. Like existing held-item actions, mounting is not crash-atomic.
Unit fixtures cover default and configured mitigation, immunity, increased
damage, configuration bounds and saved stack bounds;
CI and live verification remain pending.

### Optional rig sinking poses

`SinkingAnimation.java:34-113,152-173,190-197` and
`ShipRenderer.java:374-383` define the four sinking attitudes and local
rotation order. Optional hull and sail item displays now follow the
persisted sinking animation and retain its final attitude as a wreck.
The actor, seats and hitboxes retain their existing heading. Client-local
hurt/wave rocking remains unchanged.
Regression coverage checks the initial heading, intermediate bow-first
angles and all four final orientations; CI and live verification remain pending.

### Cruising wake particles

`Ship.java:444-445,2293-2299` emits wakes in water above 0.085 blocks
per tick in either direction. The seven hull implementations use two
layouts: `CogEntity.java:139-168`, `DhowEntity.java:134-163`,
`CaravelEntity.java:130-159`, and `BriggEntity.java:111-138`,
`GalleyEntity.java:106-133`, `DrakkarEntity.java:120-147`,
`GalleonEntity.java:147-174`. The port emits the release's dolphin,
splash and bubble positions and counts, including the distinct bow and
stern offsets and random longitudinal jitter. It uses the stock server
particle interface and the existing sampled waterline instead of vanilla
boat immersion; pitch and client-local particle settings remain approximate.
Regression coverage checks all seven layouts, reverse cruising, the speed
boundary and dry hulls. CI and real-client verification remain pending.

### Default ship names

`Ship.java:377-380` initializes the custom name from the capitalized hull
entity ID. Newly loaded and legacy unnamed hulls now publish that name
through the existing native entity naming interface; saved player-assigned
names take precedence. Regression coverage checks all seven hull defaults
and preservation of styled names across reload. Exact nameplate visibility
remains outstanding; CI and live verification remain pending.

### Staff banners

`Bannerable.java:23-45` persists the full staff-banner stack, consumes one
held banner outside creative and returns the previous banner one at a time
at ship height plus four. `Ship.java:1225-1235` orders this after lead and
sail interactions and before shields. All seven hulls accept the sixteen
vanilla banner items from either hand. The actor payload preserves the
complete stack components, and survival fitting uses the existing hand/actor
transaction. Replacement persists a pending return before spawning it;
failed spawns retry on ticks, and another fitting cannot overwrite the return.
The spawn and subsequent clear are not crash-atomic, and destructive removal
before return can lose the pending item. A transient vanilla item display
follows the stock mast and is removed on unload/removal. Exact per-hull
staff geometry, rendered patterns, wave animation, modded banners and the
separate dockyard sail banner remain outstanding. Tests cover normalization,
component preservation, invalid stacks and replacement payload persistence.
CI and live verification remain pending.

### Sail dyeing

`Sailable.java:46-67,101-114` saves the canvas color and consumes one dye
from the interacting hand only when the color changes; `Ship.java:602`
defaults to white. The actor-use hook now handles all sixteen vanilla dyes
after lead handling, with a durable hand/actor payload comparison for
survival and no debit in creative. Old ship payloads default to white.
Stock wool displays change color and optional rig displays select the matching
intact or torn texture. Tests cover all dyes, same-color rejection, save
migration, invalid colors and torn rig textures. CI and live checks remain
pending. No host or ABI changes.

### Propulsion and sail input parity

`Ship.java:1058-1084,2287-2289` applies natural resistance toward zero
when speed meets or exceeds a nonnegative setpoint, rather than clamping
the resistance step to that setpoint. The port now preserves the resulting
small cruise oscillation and the separate reverse acceleration ramp.
`Sailable.java:70-99` checks forward and backward independently, so a
configured zero sail cooldown permits both requests in the same tick.
Regression cases check resistance crossing the setpoint, recovery, exact
reverse and simultaneous input across all four sail stages. The port
publishes the final sail stage per tick but preserves both ordered sound
cues when zero cooldown allows raising and lowering in the same tick
(`Sailable.java:73-94,126-128`). Cues follow the successful actor save;
the regression checks intermediate stages and the upper-stage boundary.
CI and live verification remain pending.

### Cannon impact audio

`AbstractCannonBall.java:173-177,209-215,297-307` plays a splash once per
projectile and an explosion sound for admitted living hits. The controlled
projectile now latches the first sampled water entry and plays both sounds
with the release volume and pitch range. The living-hit sound follows the
existing team and PvP admission checks. Water-cell sampling and stock sound
substitutions remain approximations; the projectile latch regression and
runtime audio verification are pending CI and coordinator checks.

### Cannon surface-water plume

`AbstractCannonBall.java:173-177,322-329` emits 200 poofs each tick a
round is in water without being submerged, rising by 0.012 blocks per
particle. Controlled rounds now emit four rising batches of 50 poofs on
surface-water movement, independently of the one-time splash sound.
The upper water sample approximates immersion; batched positions and
velocities approximate the release's client-local effect. Regression
coverage checks dry and submerged suppression, repeated surface emission,
counts and vertical spacing; CI and real-client verification remain pending.

### Cargo fill and configurable propulsion penalty

`ContainerShip.java:302-312,356-360,415-418` truncates the weighted fill
of the entire hold to a whole percentage before applying the speed modifier.
The port now does the same across all persisted pages. The server JSON
accepts `shipGeneralContainerModifier` (-500 to 500, default 10), matching
`SmallShipsConfig.java:274-275`; the dhow exemption is retained. The cargo
factor participates in the multiplicative speed calculation from
`Ship.java:843-848`, and saved speed validation admits the combined maximum
configured boost. Tests cover multi-page rounding, config bounds, fill
scaling and the exemption. CI and runtime verification remain pending.

### Gunner stations

`Cannonable.java:66-93`, `Seatable.java:309-315` and
`ShipCannon.java:123-153` reserve each manned cannon for its gunner.
Using held ammunition now fires the installed mount mapped to the player's
live seat, even without a helm or when looking toward the other broadside.
Helm volleys skip player-manned mounts, and normal passengers cannot fire.
The existing independent fuse, reload, shooter UUID and held-stack debit
are retained. Aim uses the rider's stock look relative to their own mount.
The original aim packets, Space firing, hold-first debit and powder remain
outstanding. Regression fixtures cover seat admission, reserved mounts,
independent firing and cooldown; CI and live checks remain pending.

### Sinking particles

`Ship.java:1610-1620` emits 50 bubbles and 50 splashes on every even
sinking tick, including the final tick before becoming a wreck. The port
uses the committed sinking clock and the post-descent position, with the
release's particle offsets, spread and zero speed. Horizontal spread uses
the base entity widths from Fabric `ModEntityTypesImpl.java:69-108`, not
the multipart hull footprint. Afloat and sunken ships emit neither effect.
Regression coverage checks all hull widths and animation durations.
CI and real-client particle verification remain pending; grounding damage
and sinking pose rendering remain outstanding.

### Configurable cannon propulsion modifier

`SmallShipsConfig.java:277-279`, `Cannonable.java:213-215` and
`Ship.java:843-848` define the per-mounted-cannon percentage and its
multiplication with the other speed factors. Server JSON now accepts
`shipGeneralCannonModifier` (-500 to 500, default 2.5); galleons retain
their exemption. Saved speed validation accounts for the maximum configured
cannon boost. Regression coverage checks configured propulsion, the exemption
and boosted saved speed; CI and live verification remain pending.

### Directional obstacle stop

`Ship.java:260,1058-1064,2190-2213,2232-2236` stops speed and rudder
on terrain impact and suppresses propulsion in that direction for ten
ticks, leaving opposite-direction manoeuvring available. The existing
sampled hull movement check now records the hold when translation is
blocked, excluding turn-only rejection and towing. Older payloads default
to no hold; the countdown is saved with the actor. Exact swept collision,
partial displacement remain outstanding. Regression
coverage checks the countdown, reverse escape and astern impacts; CI and
live verification remain pending.

### Grounding damage

`Ship.java:217-231,1984-1988,2112-2120,2216-2229` and
`Kalkuel.java:74-75` apply 7 damage plus 2 per km/h above 16 km/h
on a terrain stop, with a 10-block positional rearm gate and 15% crew
damage from fly-into-wall. `GalleyEntity.java:194-207` exempts its hull
and crew. Confirmed solid terrain in the existing hull sampler now uses
the same thresholds and transient rearm position, normal shield reduction
and sinking logic; missing cells or dry water samples alone cannot deal
damage. Exact swept geometry and shared ship-to-ship ram rearm remain
outstanding. Regression coverage checks speed, direction,
distance, damage and immunity; CI and live verification remain pending.

### Terrain collision audio

`Ship.java:223-225,2216-2229,2419-2424` plays an impact at hull height
plus one, silent below 4 km/h and scaled to full volume at 15 km/h.
Confirmed terrain stops now play that cue (maximum volume 1.6, pitch
0.6–0.8), with a second cue (volume 2, pitch 0.6) after an admitted
grounding ram. Reverse impacts use absolute speed; the first cue is
independent of the damage rearm distance. The existing authorized audio
manifest selects the release ship-hit sound, otherwise the stock wood
hit is used. Ship-to-ship audio and exact swept collision remain pending.
Regression coverage checks the threshold, scaling, reverse speed, cap
and independence from the damage rearm; CI and live audio checks remain pending.

### Dockyard ship work particles

`Ship.java:414-426` emits five critical particles at ship height plus 1.5
every ten ticks while a dockyard service claim is active, using half the
base entity width (`ModEntityTypesImpl.java:69-108`) horizontally, 0.6
vertical spread and 0.01 speed. The port uses the existing live service
claim and world game time (the cadence phase may differ from entity age).
Regression coverage checks cadence, inactive claims and every hull width.
Issuing paid dockyard work remains blocked by the transaction requirements;
CI and live particle verification remain pending.

### Lily pad breakthrough

`Ship.java:1842-1845,1855-1872` lets every hull clear lily pads with drops
every other tick, extending its footprint one block horizontally. The port
scans the waterline of its existing rotated hull approximation before
movement and breaks only the exact lily-pad state through the protected
entity block-break operation. Missing cells and vetoed breaks are left
intact. Exact multipart coverage and ship-to-ship swept
collision with sustained ram impulses remain outstanding. Regression
coverage checks the rotated reach and waterline; CI and live verification
remain pending.

### Configurable hull acceleration

`SmallShipsConfig.java:97-108,372-373,403-404,434-435,464-465,495-496,527-528,559-560`
defines a separate acceleration attribute for each hull (0–100).
`Ship.java:850,890,1058-1084` uses that attribute directly in both
propulsion ramps. Server JSON now accepts `shipAttribute{Hull}Acceleration`
for all seven hulls, retaining 0.010 by default and 0.007 for the galleon.
Regression coverage checks independent overrides, both directions, zero
acceleration and invalid bounds; CI and live verification remain pending.

### Drakkar icebreaking

`DrakkarEntity.java:20`, `abilities/IceBreakable.java:15-21` and
`Ship.java:1842-1845,1855-1883` restrict icebreaking to the Drakkar:
plain ice and all four frosted ice ages become source water without drops,
while packed and blue ice remain solid. The port uses the existing
every-other-tick hull scan before movement, conditionally replaces the
exact loaded ice state with neighbor and client updates, and plays one
glass-break sound when at least one replacement succeeds. Rejected or
missing states still block movement. Exact multipart coverage remains
outstanding; regression coverage checks hull eligibility and ice-state
selection. CI and live verification remain pending.

### Ship name tags

`Ship.java:1225-1249` handles renamed main-hand name tags before sail dyeing
and banners, consumes one outside creative, and assigns the ship's custom
name. The port preserves the name component in the actor payload, uses the
existing hand/actor transaction in survival, and publishes the native
entity name after the save and on reload. Unnamed tags fall through.
Off-hand-triggered main-hand naming and exact nameplate visibility remain
outstanding. Regression coverage checks named-tag admission, styled text
and save round trips; CI and live verification remain pending.

### Cannon impact particles

`AbstractCannonBall.java:229-239,311-319` emits 300 poofs and 300
large-smoke particles on every impact, even when damage is denied or a
water impact suppresses the explosion. Controlled projectile contacts now
emit those two batches at the collision position, independently of damage
and destruction settings. Misses and projectile expiry emit neither.
The host's batched spread approximates the release's individual
projectile-local particle positions and velocities. Regression coverage
checks block and entity contacts and misses; CI and real-client
verification remain pending.

### Configurable hull rotation acceleration

`SmallShipsConfig.java:97-108,372-373,403-404,434-435,464-465,495-496,527-528,559-560`
defines the per-hull rotation acceleration (0–100).
`Ship.java:370-371,849-851,893-907` divides this attribute by eight
for each steering step after resistance. Server JSON now accepts
`shipAttribute{Hull}RotationAcceleration` for all seven hulls, retaining
the released defaults. Regression coverage checks both directions, the
turn cap, zero acceleration, independent hull settings and invalid bounds.
CI and live verification remain pending.

### Configurable hull maximum speed

`SmallShipsConfig.java:97-108,372-373,403-404,434-435,464-465,495-496,527-528,559-560`
defines a separate maximum speed for each hull (0–100 km/h).
`Ship.java:356-358,843-878` converts that attribute before applying cargo,
cannon, biome, sail and oar propulsion rules. Server JSON now accepts
`shipAttribute{Hull}MaxSpeed` for all seven hulls, retaining released defaults.
Saved speed validation allows the maximum configured speed and existing
modifier bounds. Regression coverage checks independent overrides, zero
speed and invalid bounds; CI and live verification remain pending.

### Cruising swim audio

`Ship.java:444-445,2293-2299` plays the generic swim sound each tick
when an afloat ship is in water and its absolute speed exceeds 0.085
blocks/tick. The port emits that cue at the hull position with volume
0.05 and randomized pitch 0.8–1.2, using its existing waterline sample
as an approximation of vanilla immersion. Regression coverage checks the
strict threshold, both directions and the water gate. Per-hull wake
particles and live audio verification remain outstanding; CI is pending.

### Cargo destruction gamerule

`Ship.java:2508-2510` gates both cargo and mounted cannon drops on the
entity-drops gamerule. The removal callback now applies the same gate to
cargo as the existing wreck cannon path. Disabled or unavailable gamerules
produce no cargo drops; ordinary unload never queries the rule or drops
items. Regression coverage checks the removal and unload decisions;
CI and live verification remain pending.

### Cannon muzzle trail

`AbstractCannonBall.java:44,54,180-196,363-411` delays the ship-fired
trail by two projectile ticks, interpolates six points per movement,
adds the dense poof/flame plume on counters two and three, and stops
after counter seven. Controlled rounds now emit those batches along
unobstructed movement, using the release ball width
(`ModEntityTypesImpl.java:46-50`) for flame spread. Batched velocities
approximate the original client-local particle motion; impact effects
remain separate. Regression coverage checks timing, counts and spacing;
CI and real-client verification remain pending.

### Configurable hull maximum rotation speed

`SmallShipsConfig.java:97-108,372-373,403-404,434-435,464-465,495-496,527-528,559-560`
defines the per-hull maximum rotation attribute (0–100).
`Ship.java:361-367,849,893-907` converts it to degrees per tick as
1.8 + 0.1 times the attribute and caps steering in either direction.
Server JSON accepts `shipAttribute{Hull}MaxRotationSpeed` for all seven
hulls with release defaults; saved rudder validation admits the largest
configured turn rate. Regression coverage checks default and overridden
caps, both directions, save round trips and invalid bounds. CI and live
verification remain pending.

### Stock display sinking poses

`ShipRenderer.java:374-383` and `Ship.java:1589-1620,1646-1649` define
the ship-local sinking attitude and its retained final pose. Stock block
displays now share the optional rig's rotation and rotate each local
offset about the same hull origin, keeping the fallback assembled as it
sinks and after it becomes a wreck. Regression coverage checks heading,
the initial sinking pose and the final bow-first offset; CI and live
visual verification remain pending.

### Native hull hit audio classification

`Ship.java:2345-2349` suppresses the heavy hull hit cue for projectile-tagged
damage. The native damage callback now classifies the target's eight vanilla
projectile damage keys independently of shooter identity, including ownerless
projectiles, and retains the heavy cue for indirect vanilla explosions.
Controlled cannon impact audio is unchanged. Custom damage types retain the
previous indirect-source heuristic; datapack tag overrides require host tag
access. Regression coverage checks the vanilla projectile keys, indirect
explosions and fallback; CI and live verification remain pending.

### Signed propulsion ceiling

`Ship.java:843-848,863-888` applies the configured speed ceiling to
the sail and oar setpoint even with furled sails, then applies the
manual ahead floor or astern override. The port now follows that order
when configured penalties exceed 100%, preserving the release's signed
setpoint instead of silently replacing it with zero on idle input.
Regression coverage checks idle, ahead and astern under a 200% cargo
penalty; CI and live verification remain pending.

### Cannon friendly fire during dockyard work

`Ship.java:734-740,760-770` excludes a ship under dockyard work from
helmsman eligibility, and `AbstractCannonBall.java:269-273` checks alliance
against that eligible helmsman. The port now skips the allied-helm veto
while its existing service reservation locks the ship, as it already does
for sinking and sunken hulls. Own-crew damage protection is unchanged.
Regression coverage checks idle, vacant, working and wrecked hulls;
CI and live verification remain pending. Paid job admission and NPC
helmsmen remain outstanding.

### Legacy sail pool migration

`Sailable.java:50-58` restores the full mast-sized canvas pool on load
when saved sail health is exactly the old single-sail value of 100 HP.
The port now persists this migration for multi-mast hulls on actor load;
single-mast hulls, missing fields and other saved values retain their
existing behavior. As in the release, a damaged multi-mast hull saved
at exactly 100 HP also receives the migration on reload. Regression
coverage checks all seven hulls and the saved-value boundary; CI and
live verification remain pending.

### Configurable dockyard upgrade cost quotes

`SmallShipsConfig.java:339-340` defines `shipUpgradeCostModifier` (1–1000,
default 100 percent). `Ship.java:1752-1757` rounds each positive base cost
after scaling and enforces a minimum of one material. The read-only
dockyard quotes now apply that setting to all seven hulls. Upgrade effects,
affordability and paid job admission remain outstanding.
Regression coverage checks rounding, minimum cost, defaults and bounds;
CI and live verification remain pending.

### Creative discard cargo suppression

`Ship.java:2352-2363,2503-2513` discards a ship struck by a crouching
creative player without running the normal destruction drops. The port
now suppresses the removal callback's cargo drops for this direct discard,
while still cleaning up displays. The marker is transient and cleared if
discard fails. Normal wreck destruction retains its entity-drops gamerule
gate, including when an eligible wreck is struck by a creative player.
Regression coverage checks the creative discard and ordinary destruction
decisions; CI and live verification remain pending.

### Configurable dockyard upgrade installation time quotes

`SmallShipsConfig.java:343-344` defines `shipUpgradeTimeModifier` (0–1000,
default 100 percent). `ShipUpgrade.java:23,35,47,106-118` scales the 900/600/600
tick installation times, rounding to whole ticks and allowing zero.
Read-only dockyard quotes display the configured installation times in ticks.
Upgrade effects and paid job admission remain outstanding.
Regression coverage checks rounding, zero, defaults and bounds;
CI and live verification remain pending.

### Dockyard upgrade removal time quotes

`ShipUpgrade.java:23,35,47,115-118,148-151` scales one third of the
base installation time and enforces a minimum of 20 ticks for removal.
The read-only dockyard quotes now show those times using the same
`shipUpgradeTimeModifier` setting, even when installation is instantaneous.
Installed upgrade state, refund delivery and paid jobs remain outstanding.
Regression coverage checks rounding, the minimum and configured extremes;
CI and live verification remain pending.

### Sail adjustment cooldown on reload

`Ship.java:342` initializes the sail adjustment timer to zero, and
`Sailable.java:46-68` does not persist it with the sail state.
The port now clears the timer on actor load, preserving it between ordinary
payload reads and ticks. The current sail stage and legacy canvas migration
remain intact. Regression coverage checks the saved timer, actor-load reset
and simultaneous canvas migration; CI and live verification remain pending.

### Dockyard upgrade removal refund quotes

`SmallShipsConfig.java:347-348` defines `shipUpgradeRefundModifier` (0–100,
default 30 percent). `ShipUpgrade.java:110-113,130-145` floors the current
configured material price times the refund fraction, allowing zero.
Read-only dockyard quotes now show the material refunds alongside removal
times. Installed state, actual refunds and paid jobs remain outstanding.
Regression coverage checks configured prices, flooring, zero and full
refunds, plus config bounds; CI and live verification remain pending.

### Separate steering and translation collision

`Ship.java:913-926` resolves the turn before calculating forward or reverse
motion. The port now checks the proposed heading at the current position
before checking translation, retaining the old heading and clearing the
rudder when the sampled turn is obstructed. Drive can continue along the
old heading if that path is clear; an admitted turn survives a subsequent
translation stop. Exact swept rotation and partial displacement remain
outstanding. Regression coverage checks accepted and rejected turns in
both drive directions; CI and live verification remain pending.

### Sail dyeing on wrecks

`Ship.java:1196-1198,1225-1238` and `Sailable.java:104-111` allow
changing the sail color on a sinking or sunken ship when its interactions
are unlocked. The port now admits those states through the same saved
actor and held-dye transaction as an afloat ship. The dockyard lock,
same-color rejection and survival dye consumption remain in effect.
Regression coverage checks afloat, sinking and sunken states and unchanged
colors; CI and live verification remain pending.

### Cargo opening game event

Opening a hold also alerts idle nearby visible piglins to an attackable
player, even when wearing gold. The alert sets Pumpkin's native goal target;
vanilla's separate timed piglin anger brain memory is not yet modeled by
Pumpkin, so target lifetime follows the native engine.

`ContainerShip.java:138-142` emits the container-open game event at the
hull with the opening player as its source. Successful managed hold
opens now emit that event; failed opens and the page chooser alone do
not. The stock page interface can emit it again when another page opens.
Explicit piglin anger remains outstanding. Regression coverage checks
successful and rejected opens; CI and live verification remain pending.

### Cannon lifetime outside water

`AbstractCannonBall.java:185-195` applies the 200-counter limit only
while the projectile is in water; grape pellets expire after counter 40
regardless of immersion. Solid and chain shot now continue through loaded
dry terrain past 202 completed movement ticks and expire upon entering
water at that age. The controlled carrier still expires if its collision
cell is unavailable past the old lifetime limit. Regression coverage
checks both ammunition limits in dry and wet conditions, including the
saturated age; CI and live verification remain pending.

### Directional obstacle hold on reload

`Ship.java:324-327,639-679` keeps the post-impact drive lockout in transient
fields, outside the saved ship data. Actor load now clears the port's signed
obstacle hold while ordinary payload reads preserve it. Regression coverage
checks ahead and astern lockouts before and after load; CI and live
verification remain pending.

### Propulsion and rudder on reload

`Ship.java:583-584,639-679` initializes propulsion and rotation speeds to
zero and omits both from save data. Actor load now clears both values while
ordinary payload reads retain live motion. Heading and sail stage remain
saved. Regression coverage checks ahead, astern and turn-only motion;
CI and live verification remain pending.

### Staff banners on wrecks

`Ship.java:1196-1198,1225-1238` and `Bannerable.java:37-48` allow
staff banner fitting on unlocked sinking and sunken ships. The port now
admits these states through the existing hand/actor transaction while
retaining the dockyard lock and pending banner return protection.
Regression coverage checks fitting and replacement in all three hull
states. CI and live verification remain pending; exact staff rendering
and crash-atomic banner returns remain outstanding.

### Lead attachment before holder restoration

`Ship.java:1055-1056` and `Leashable.java:234-242` allow a new lead
when the saved holder has not resolved. An unbound native ship now
accepts a replacement player lead despite the pending saved UUID,
while malformed saved data and existing native connections still block
attachment. The existing save and attachment rollback path is retained.
Regression coverage checks the pending, vacant, connected and malformed
states; CI and live verification remain pending. Fence mooring and exact
holder loss detection still require host support.

### Dockyard modification batches

`DockyardBlockEntity.java:390-611,807-966` and `DockyardMenu.java` describe
distinct modification rows, aggregate costs and duration, and persisted work.
The stock menu binds its selection to the yard incarnation, dimension and ship
UUID; it rechecks current rows and validates the complete plan before debiting
any materials. Repairs are not mixed with modifications. The first saved step
retains the legacy JSON keys and additional steps are saved alongside it.
Completion applies the steps to one payload and at most one replacement for
each named actor datum, clears the claim and retains refund intent in the yard
in one guarded transaction. Each returned stack is then published using the
existing journaled block-output operation; a rejected publication leaves the
intent intact. Tests cover conflicting row selections, repeated cost
aggregation, legacy save decoding and the persisted multi-step refund queue.
Each fitting row now selects its own main-inventory slot. The final plan
validates the live stack, reserves its exact preimage once and checks the
combined count before any debit. A missing or out-of-range slot rejects the
whole batch. Quick single-item fitting buttons still use the held slot.
Lease expiry no longer lets a second yard replace a paid job while the
original yard is unloaded or retains the matching unfinished service record.
The original job can resume when its yard and actor load again; a malformed
yard record fails closed. Exact three-participant crash recovery and live
menu behavior remain unverified.

### Idle NPC helm and repeated mooring clicks

The release checks the actual driver seat before furling canvas
(`Ship.java:743-770`, `Sailable.java:33-43`). A seated, eligible helm
with an expired input frame now supplies neutral keys; it does not reuse
old steering keys or furl canvas until the helm is absent.
`Leashable.java:295-298` also consumes a repeated click on a moored
fence during its ten-tick cast-off delay. The lead-item path now consumes
that click instead of letting vanilla undo the knot.
Restoring a saved mooring now verifies the knot occupies the exact saved
post and snaps an overlong rope once that post loads, even if the host
cannot recreate a knot beyond its attachment range. An unloaded post
still preserves its saved rope. Knot removal versus unload remains a
host limitation.
Successful fence-knot restoration also restarts the ten-tick cast-off
delay, as `Leashable.java:85-92,189-199,295-298` does. Rejected
attachments retain the prior saved mooring.
Cast-off now requires the resolved native holder to be a knot at the
same saved post, as `Leashable.java:290-300` requires. A saved rope
awaiting restoration or a stale holder is not detached by a fence click.
The validated use ray selects one fence action for lead and empty main-hand
clicks. Held ships update their saved post and native link before eligible
native mobs join the same knot. Otherwise a native mob held by the clicking
player within the seven-block box takes precedence over cast-off. A mob
held by another player or already tied to the knot leaves cast-off available.
When there are no eligible ropes, Small Ships suppresses the wider vanilla
leash scan and leaves ordinary item use available, including the off hand.
Java packet fallback also requires the same reach, line of sight and
spawn-protection checks. Vanilla fence use outside Small Ships retains its
ordinary selection.
Attachment and restoration require both loaded fence terrain and an active
entity chunk. The engine rechecks the fence and exact live destination during
the transfer, so a late activation can reuse the saved knot. Rejected
attachments leave the saved rope record alone. Successful attachments
publish the record and live link before ordinary chunk snapshots resume.
The focused two-bot, cooldown, drop count and cross-chunk restart checks await
the integrated preview. Native shears clear the matching saved rope record
before unlinking and dropping the lead. The shearing fixture checks that the
rope stays detached when the old post is clicked and exactly one lead drops.

### Partial hull contact

`Ship.java:250-254,2190-2203` treats a contact as a propulsion impact
only below one quarter of the intended horizontal travel (a squared
movement ratio of 0.0625). The existing swept-part query now uses that
threshold for both directions; side-sliding retains propulsion.
The drive-only query excludes external ram impulses and vertical settling.
Unavailable collision data remains fail-closed without inventing an
impact. Native buoyancy, friction, and exact host-level collision physics
remain outside this change.

### Service target destruction

`DockyardBlockEntity.java:570-574,743-747,807-851` finishes the timer
without applying work or issuing removal refunds when the ship is gone.
An explicit native destruction event now marks the exact unfinished yard
job, and the loaded yard runs out its timer without publishing unearned
refunds. Already completed refund intent is untouched. Unload alone is
not proof of destruction; recording this event with an unloaded or
contended yard, and crash-atomic destruction plus yard cancellation, still
require a host-level durable removal record.

### Hold and cannon display

Cargo holds and the ground cannon advertise managed layouts with the corresponding release texture loaded from an authorized local Small Ships JAR. The cannon retains its existing single writable slot; the other eight are display-only. Missing artwork falls back to the generic managed screen. While aiming, a seated helm or gunner receives a private broadside line with the count of ready cannons and a crosshair-side picker with the actual available round counts. The picker uses the same registered item models as the pack, skips unavailable types, and releases the wheel when empty. Ground cannon destruction journals the exact saved slot with the actor's removal. Check both roles, dismount while the HUD is visible, and verify that ordinary cargo transfers still round-trip. Ship sidebar and heraldry rendering still need presentation work; the new carriage motion, drop archive and picker need integrated runtime checks.
