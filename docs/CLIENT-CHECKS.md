# Java 26.3 client checks

Run these checks with the isolated real Minecraft 26.3 client and the server resource pack.

### Small Ships 2.0.2

- **[review]** Use the local release package with the optional renderer enabled. The [oak cog check](../tests/client/small-ships-release-art.txt) observed animated frames for both hull and sail and captured a patterned banner. Compare the waterline, sail attachment and banner motion with the original while turning and changing sail state. Repeat for the other hulls. The generated checks cover the 14 default hull and sail models, but cannot judge motion or alignment.

### Farmer's Delight cutting board

- **[review]** Put two raw beef on a cutting board and restart. Check that the board still shows the beef, then cut once with a flint knife. One beef should remain, with a knife sound and food particles. The [client check](../tests/client/farmersdelight-cutting-board.txt) timed out waiting for terrain before the board interaction. The [server check](../tests/scenarios/farmersdelight-cutting-board.txt) passed, including tool wear and restart.

### Alex's Mobs swimming

- **[review]** In a deep tank, summon a Sea Bear, Hammerhead Shark and Skelewag in turn. Check that each swims underwater with its own appearance and bounds. The [swimming check](../tests/client/alexs-mobs-swimming.txt) checks logical types, carriers and render errors. Watch the Sea Bear descend toward the bottom. In a tank with a shallow bank, check the Anaconda, Alligator Snapping Turtle, Terrapin and Murmur for smooth movement and connected body segments as they approach the shore.

- **[review]** Watch a catfish approach a sea lantern and a fish stranded beside a shallow pool. Compare the approach and flop with 1.22.9. The [client check](../tests/client/alexs-mobs-catfish-swimming.txt) follows the catfish to the lantern. The generated water check verifies the first target, which cannot guarantee that a fish reaches the water.

### Release sounds on 26.3

- **[review]** Polish Rose Quartz with a Deployer, hatch a dinosaur egg on Fern Thatch and tie a ship to a fence. Compare the sound, volume and distance with the original mods. The [client check](../tests/client/release-sound-ids.txt) heard the sanding, cracking and hatching events and verified the polished item and seated hatchling. The [mooring scenario](../tests/scenarios/w1-small-ships-shear-mooring.txt) checks the lead sound.

### Refined Storage 3.2.1 (#46)

- **[verified]** The [controller scene](../tests/client/refinedstorage/controller-state.txt) checks 9, 10, 299, 300, 399 and 400 units at the default capacity, a conflicting controller, a black controller and restart. With only packaged resources, the equivalent scene showed coal, redstone, gold and diamond blocks for the four default-color stages. The powered black controller showed black concrete.
- **[verified]** [Charge recovery](../tests/client/refinedstorage/controller-charge-item.txt) kept 731 units across mining and placement. The [network bridge](../tests/client/refinedstorage/network-bridge.txt) retained the purple transmitter through its state changes and restart.
- **[verified]** The [inventory scene](../tests/client/refinedstorage/controller-inventory.txt) checks the actual model face textures at 0, 19, 20, 599, 600, 799 and 800 units with capacity 2,000. Empty items show the powered color. A black controller carrying 200 units shows the low-charge texture and a cyan creative controller keeps its color. The [mining scene](../tests/client/refinedstorage/controller-charge-item.txt) checks the recovered item's full-color icon before placement.

### Simple Storage Network Receiver (#47)

- **[verified]** The [26.3 client](../tests/client/storagenetwork-receiver.txt) drew Unbound, Active and Dormant at (8, 18) in their release colors and the bound address at (8, 58). It followed Root removal and replacement without reopening, kept the installed upgrade through restart and returned exactly one. The slot at (80, 35) showed its hint only inside the empty slot.

- **[review]** Bind a Receiver to a distant Root and place it in the Nether. Compare the binding tooltip and the readability of long addresses at small GUI scales with 26.1.2-1.13.2. The automated client check uses a short Overworld address.

### Simple Storage Network Cradle (#47)

- **[verified]** The client measured the first, center and last slots of the 3×3 grid, checked a hidden slot, the player inventory and the hotbar, then transferred a shulker box and recovered its contents after restart.

- **[review]** Fill the corners and center with different colored shulker boxes and Refined Storage disks. Compare their spacing, rotation and height with 26.1.2-1.13.2 from above and at eye level. Check the readability of the centered slots at small GUI scales. The [client check](../tests/client/storagenetwork-cradle.txt) measures the first display's pose and tracks a marked stack through a restart.

### Simple Storage Network filters (#47)

- **[verified]** The [four filter screens](../tests/client/storagenetwork-filter-screens.txt) match the release's sample positions and player inventory. The client changed priority, redstone, allow list and a four-digit operation limit. A stale field edit and comparison click left a newer setting intact. The [operation sample](../tests/client/storagenetwork-operation-samples.txt) copied the same seven marked items twice, cleared both samples and imported a new one from a barrel. The original items retained their count and components.
- **[review]** Compare the icon highlights, priority text and count field at small and large GUI scales with 26.1.2-1.13.2. Install an operation upgrade by using it on a cable before opening the screen. Direct insertion through the upgrade slots remains open.

### Simple Storage Network processing (#47)

- **[review]** Attach a processing cable to a Crafter. In Crafter mode, set three planks across the top and sticks in the center and bottom middle. Check the preview, skip control and empty cells at a small GUI scale. Queue one pattern, then power the Crafter. Expect one wooden pickaxe.

- **[review]** Open a processing cable attached to a furnace. Compare the input and output samples, cycle buttons, enabled state and face selectors against 26.1.2-1.13.2. Check that changing a count leaves the real sample in the player's possession and the saved counts readable at small GUI scales. The [processing menu check](../tests/client/storagenetwork-processing-menu.txt) uses the mouse wheel on both 3?3 grids, verifies right-click and shift-right-click, queues smelting and checks the ore, ingot and retained sample. The [slot check](../tests/scenarios/storagenetwork-processing-slots.txt) covers gaps, restart and cycle reset. The menus use item icons for control buttons.

### Simple Storage Network crafting (#47)

- **[review]** Open a stocked Network Crafting Table and a bound Crafting Remote. Check the visible list, 3×3 grid, result, clear, craft mode, paging and sort labels at a small GUI scale. Compare both screens with 26.1.2-1.13.2. The server currently uses a six-row container layout.
- **[review]** Have two players use one table. Watch the cursor while taking half a stack, returning one and shift-crafting from the last shared ingredients. Check for a briefly duplicated stack or a grid visible to the wrong player. Closing a remote currently returns the grid to its owner. The [cross-dimension remote check](../tests/client/storagenetwork-remote-menus.txt) verifies the cursor, shift deposits, per-item crafting mode, refill and clear.

### Harness triage (#1038)

Tags classify the existing acceptance checks, not their execution status. A compound check marked review still needs its objective assertions automated; only the visual residual is reviewed. Historical headings saying pending manual execution are not exemptions.
Snapshot at the 2026-12-04 first-slice audit: 120 top-level sections and 462 leading acceptance markers (75 auto, 386 review, one manual-primary). Five additional manual residual markers are embedded within review checks. These are classification counts, not pass counts.
- **[auto]**: exact state, input, inventory, text, timing, model identity, or other measurable assertion; may need additional testkit/backend capabilities.
- **[review]**: run the measurable assertions, capture fixed-camera screenshots or short frame sequences, and have an agent inspect the appearance against the released reference. An observation unavailable to the harness stays BLOCKED; a screenshot alone never passes.
- **[manual]**: only the explicitly named residual requires a person or coordinated additional graphical clients; other parts still get scenarios. One graphical client per machine; use headless bots for additional players whenever possible. No owner profile, worlds or launcher access.

Existing protocol-bot evidence is useful fixture material, not real-client PASS. No check is marked executed by this triage. Add passing tests/client paths and exact assertion/review scope only after a real-client run. Existing saved-world checks must use isolated fixture copies, never the owner's saves. The report-recording item is an administrative follow-through, not an extra scenario.

Unverified oldest-check scenario drafts are preserved on the [pending coverage branch](https://github.com/devmogged/moddedMC-rust/tree/feat/client-oldest-checks-pending-1038-20261204). Their presence does not establish acceptance; each still needs execution, assertion review, and relevant screenshot inspection before being included as passing coverage.

#### Capability inventory for parts A/B (#1036/#1037)

The v1 protocol already covers `join`, `wait_resource_pack`, `camera`, `wait_chunks`, `screenshot`, `assert_model`, `assert_renderer`, `assert_render_state_changes`, `assert_no_render_errors`, `read_screen`, `slot_click`, `slot_drag`, `scroll`, `screen_key`, `type_text`, `assert_sound`, `assert_particle`, `frame_stats`, `jvm_stats` and `log_tail`. The harness adds `client-step`, `teleport`, `assert_result`, `world-file`, `restart` and reconnect orchestration. This is enough for the first five scenarios and the deliberate model regression. The following are the remaining protocol gaps or stronger observations needed by the wider checklist. Names below describe requirements, not new wire commands; additions must be agreed with A/B and documented before scenarios use them.

| Priority / check families | Missing capability or stronger assertion |
| --- | --- |
| First five: Create machinery, entity presentation | `assert_model` exposes baked model IDs, particle/quad sprite IDs, quad counts and missing-texture detection; `assert_renderer` exposes renderer identity, carrier renderer and custom texture resource. Still needed for broader coverage: expected signed direction/rate/angle, display counts/absence, and entity selection by tag/type/position when a fixture UUID is unavailable. |
| All placement, Quark palettes, doors, pipes, scaffolds, wireless controls | `camera`/`look_at` return the hit type, position and block position or entity UUID. `move`, `jump`, `sneak`, `use`, `attack` and `key_press` provide basic input. `use` and `attack` accept `"sneaking":true` to combine them with Sneak. Merged [#1512](https://github.com/devmogged/moddedMC-rust/issues/1512) adds live entity AABB/eye height, exact pick face/distance and scoped debug hitbox capture. Still needed are client-observed block state/properties and light, block collision/outline boxes, first/third-person selection, offhand use/attack and movement/input combinations. A reported target alone is not proof of collision or outline parity. |
| Recipe books, Quark crafting/stonecutting, companion Creative tab, RS, CEI, Create logistics | `read_screen`, `slot_click`, `slot_drag`, `scroll`, `screen_key`, `type_text` and `assert_result` cover basic menus, slots, cursor and text entry. Still needed: recipe IDs and selected recipe/tab state, stable widget/control IDs and coordinates, hover observations, tooltip style/glint/full components, slot coordinates/menu revision, outside-window clicks, key chords and cursor corrections/flicker sampled across client ticks. |
| Food, XP, compass, armor, radiation, Chunky | `ping` reports the current dimension and `read_screen` reads menu contents. Still needed: local health/food/saturation/XP/effects/equipment/cooldowns, compass target/needle angle and durability bar, HUD/chat/action-bar/subtitle text, statistics, and an explicit dimension-transition wait/assertion. |
| Animated machines, overlays, custom mobs, trains, logistics | `assert_renderer` identifies the renderer, carrier class and custom texture; `assert_render_state_changes` checks a supported property (currently item-display `rotation`). Merged [#1511](https://github.com/devmogged/moddedMC-rust/issues/1511) adds `entity_presentation` from completed world frames, including pose, keyframes, progress, layer visibility and hurt overlay. Still needed: text/item display content, expected direction/rate, tracked-entity positions/counts and cleanup over bounded frame sequences. |
| Audio, particles, visual effects | `assert_sound` and `assert_particle` report observed IDs/counts and client ticks. Still needed: source/origin, position, sound category, volume, pitch, audience and loop start/stop; particle position and parameters; and timing windows that distinguish playback/creation from packet receipt. |
| Restart, configurations, fixture variants and multi-player | The harness supports isolated `world-file` staging, graceful `restart`, reconnect, `client-step`, headless bots and frame/JVM/process resource reports. Still needed: generic pre-start config/datapack/saved-world/asset staging and forced-process-crash recovery. Use bots for additional players; a second simultaneous graphical view is manual only where the comparison truly requires it. Keep assets and goldens in ignored cache; never use production saves or global input. |

Use real client plus headless observers for multiplayer state checks. Treat unknown model/renderer identity, missing prerequisite assets, unavailable commands and unimplemented gameplay as BLOCKED, not manual exemptions or successful assertions. Review still requires a report with meaningful automatic assertions and inspected screenshots; exact visual fidelity is a separate verdict.

## Vanilla Survival and the End

- **[review]** Watch an Elder Guardian and an ordinary guardian at the ocean monument near (1760, 70, -1360) on seed 12345 in Creative with Night Vision. Capture the turn toward a path, the spikes retracting during the swim and the spikes extending again at rest. The [monument scenario](../tests/scenarios/survival-monument-elders.txt) checks survival through a restart separately.

- **[auto]** [Survival crafting](../tests/client/survival-crafting.txt) uses the stock crafting screen, takes four planks from one oak log, restarts the server and checks the same four planks after reconnecting.
- **[auto]** [Survival enchanting](../tests/client/survival-enchanting.txt) buys the first sword enchantment for one level and one lapis. It checks the remaining lapis after closing the menu and the enchanted sword and XP after reconnecting.
  The Java 26.3 run with all 33 BUJA packages passed 46/46 steps after [the enchantment registry sync fix](https://github.com/devmogged/mmc-engine/pull/140). The report is under `run/survival-playthrough/20261208-174836-25091f88/client-enchanting.json` in the Sol survival worktree. The tested server SHA-256 is `1E0393391AE4F7E8BA1258E6963CFA271B6C6F754DD66A9ABA0FE1BFE7AFA794`.
- **[blocked]** The full-pack [carried-chest piston check](../tests/client/quark/piston-carried-chest.txt) joined and loaded the resource pack on the engine #146 candidate. The camera step timed out before the piston moved. The player settled at Y=48 while the fixture expected Y=150. The report is `cache/handoffs/sol-survival-piston-chest-client.json` in the Sol survival worktree.
- **[auto]** [Active raid restart](../tests/client/survival-raid-active-wave-restart.txt) checks that the first Easy wave retains exactly its original scoreboard-marked raider UUIDs, then kills one member and advances to wave two. The Java 26.3 no-mod run passed 60/60 steps, with the four original raiders restored, four screenshots inspected (full raid bar before and after reconnect, three-quarter bar after one kill, full bar during wave two), and no render errors. The fixture provisions the bed and Bad Omen through commands; the headless scenario exercises placement and bottle consumption. Both fixtures move the naturally spawned wave within the village radius before saving to isolate restart from ordinary distance-based removal. Evidence: #2179, root `6ed196664c`, engine `247b913c9`, server SHA256 `6BF8BF5277E0931C0A23A87D3DA50793A5E44DE639B21C36E7FD957A22987901`.
- **[auto]** [End entry](../tests/client/survival-end-entry.txt) enters the End in Survival, checks that the dragon has moved away from its spawn, hits one crystal through the client, and reconnects after restart. It verifies that the original dragon and nine crystals remain and captures the crystal before the hit, after the hit and after reconnecting. The headless entry scenario exercises simulation distance 3.
- **[auto]** [Dragon victory](../tests/client/survival-dragon-victory.txt) prepares the last hit on the naturally spawned dragon. The Survival client aims at a dragon part and lands the hit with a sword. It captures the death animation and checks that the exit portal stays open after reconnecting.
- **[review]** Watch one continuous fight with the companion client to review airborne bow hits, perched melee and the transition from the death animation to the gateway opening.

## Alex's Mobs desert presentation (pending coordinator execution)

- **[review]** Stage the permitted 1.22.9 assets as described in COMPANION.md. Join with two matching 26.3 companions, summon a gazelle, roadrunner and rattlesnake with unique tags, and verify that both clients see the corresponding source textures and geometry in place of their vanilla carriers. Check a nearby ordinary carrier of each species to ensure it retains its vanilla model and layers. **[manual]** simultaneous view of two graphical clients requires a separately coordinated second graphical client; use one real client and a bot for all other assertions.
- **[review]** Name the exact roadrunner Meep and verify its alternate texture on both clients. Trigger the tagged rattlesnake's bite with a nearby target; compare the explicit keyframe timing with the release. Walk one viewer out of tracking range, then re-enter during a later pose and verify that its state agrees with the other viewer. **[manual]** same-pose comparison of two simultaneously rendered views requires another graphical client; run the texture and keyframe checks separately.
- **[review]** Unload or kill the tagged mobs, reconnect, change dimension and reload the pack; verify that reused entity IDs do not inherit stale presentation. Repeat with the optional model assets absent and verify ordinary carrier rendering. Check zero-thickness model planes, lighting, hurt overlay, visibility, and fallback audio. Procedural locomotion and juvenile rendering are not yet equivalent to the release.

The three-species renderer, Meep/bite, reconnect and fallback drafts are
preserved on [the pending client scenario branch](https://github.com/devmogged/moddedMC-rust/tree/feat/client-first-scenarios-pending-1038/tests/client/alexs-mobs).
The staged package failed registration before pack reload (#207); these
checks remain open. The simultaneous two-client comparison remains manual.

The merged [isolated timeline fixture](../tests/client/pack/entity-presentation-timeline.txt)
passed 29/29 under #1511: the released rattlesnake model and texture, three
bite keyframes, completed sequence, restored idle pose and ordinary rabbit
control were observed from completed client frames. The inspected screenshot
showed the textured snake and separate rabbit on stone. This validates the
client presentation capability, not the full-port registration or bite AI;
the [full-port timeline scenario](../tests/client/pack/entity-presentation-rattlesnake.txt)
still requires that package to register.

## Animal feeding and Rich Soil Farmland

Load Alex's Mobs, Alex's Caves and Farmer's Delight together.

- **[manual]** Drop a dinosaur nugget and rotten flesh by a tiger. The tiger should eat the nugget and leave the rotten flesh. Check the eating sound and the blessing effect when awarded. A snow leopard should wait until a dropped trilocaris tail is over 30 ticks old before eating it.
- **[manual]** Give an untamed kangaroo a carrot beside a sculk sensor. The bot verifies the horse eating sound and the kangaroo's eat event. The sensor stayed inactive during the first run. Check vibration delivery separately.
- **[review]** [The farmland scenario](../tests/client/farmersdelight-rich-soil-farmland.txt) verified the distinct displays for Rich Soil, dry farmland and fully hydrated farmland on Java 26.3. Compare the top textures and reduced farmland height in the screenshot.

## Alex's Caves fish buckets

Build the local release pack with `scripts/stage-alexscaves-release-assets.py` and pass the resulting ZIP to `scripts/pack-mod.ps1 -AssetPack`. The art checks require the original models and textures.

- **[auto]** [The fish bucket scenario](../tests/client/alexscaves-cave-fish-buckets.txt) passed 33/33 steps on Java 26.3. It distinguishes a Radgill bucket from an acid bucket, releases the fish into acid, verifies the empty bucket and checks the blue and yellow Sweetish Fish colors in separate hotbar slots. Both sprites contributed 40 pixels in the expected color.
- **[manual]** Compare live swimming, jumping, flopping and species appearance with Alex's Caves 2.0.2. Bucket artwork and survival checks do not verify those behaviors.

## Farmer's Delight Nether Salad (issue #18)

- **[review]** In Java 26.3 Fabric with the companion, collect crimson fungus, warped fungus and a bowl. Check that the recipe unlocks and that placing all three ingredients in a crafting table produces the released Nether Salad model.
- **[auto]** Eat the salad in Survival at low hunger. From empty, expect 5 hunger, 4 saturation and the bowl in the selected slot. Eating from a stack leaves the remaining servings and returns a bowl to inventory.
- **[auto]** Open the inventory after a serving applies Nausea. The effect should last 12 seconds, with a 30% chance per serving.

Crafting, eating, the bowl return and the Nausea display passed on Fabric with Farmer's Delight 1.21.1-1.3.4 behavior. The server recorded `minecraft:nausea` at 237 ticks remaining. The Survival scenario and a deterministic component test cover the food values, bowl return and exact effect configuration.

The [Nether Salad client scenario](../tests/client/farmersdelight/nether-salad.txt)
passed 113/113 on 2026-12-05. Actual crafting-table input required all three
ingredients; the output had the correct name and textured salad icon. Server
checks proved exact ingredient consumption, full-hunger rejection, five food
points and four saturation from empty, bowl return, and one remaining serving
plus one bowl when eating from a stack of two. All three screenshots were
inspected: the crafting result, held empty bowl with depleted hunger bar, and
the remaining salad/bowl inventory. No render errors or focus stealing.
Recipe-book unlock, effect display and a statistical Nausea comparison remain
pending; the existing deterministic component test covers the source chance
and duration. Tested server SHA-256
`7DDBEA90CA44DB2F60D6A50DE0930BB178AC01D46F3303FD23217C149A92597E`,
runner `CAC32C343A6DECDAF9BCD1D70AE1B39AC15BC4C539786425F17DC1F62242D121`,
Farmer's Delight MMC `E99B721863FA31648DE10B7894326BF2F936F9E883D07D65CA988E2FADB28A5A`
(retained package from `258bc5e28`, with unchanged port source at test base
`07086e1e9`). Report: W8
`cache/client-runs/w8-current-main-nether-salad-dec05-v1/842e688ee5e0f09958b1959b7ce94e6a/run-000001a247b67da5-195fa0eca452428f9b652e2d92ab3c66/report.json`,
SHA-256 `19D53FCACD1739D51A8FF7100E8D52864C1FA99D9D4CE786D95EED6C80F2F4DC`.

## Farmer's Delight canvas signs and food effects

- **[auto]** The [canvas signs client scenario](../tests/client/farmersdelight-canvas-signs.txt) passed 43/43 on Java 26.3. It opens both native sign editors, types on both signs, and checks front text colors, the hanging sign's back color and render diagnostics. The Survival scenarios cover all four mounts, a custom dark-background list, waxing and restart.
- **[auto]** The [food effect client scenario](../tests/client/farmersdelight-nourishment.txt) passed 39/39. The [Comfort cycle](../tests/client/farmersdelight-comfort-overlay.txt) passed 50/50 and captured the sheen on filled and empty hearts. [Disable Nourishment](../tests/client/farmersdelight-nourishment-disabled.txt) and [disable Comfort](../tests/client/farmersdelight-comfort-disabled.txt) each passed 58/58 in a fresh isolated client with both effects active: framebuffer assertions require the enabled overlay's released pixel color and zero pixels of the disabled overlay, with effect-free baseline and cleared controls.
- **[auto]** The [Nourishment healing tint scenario](../tests/client/farmersdelight-nourishment-healing-tint.txt) passed 37/37. An injured and saturated player receives the normal gilded-pink icons with natural regeneration disabled, the red healing tint after enabling it, and the normal icons again when disabled. The pixel counts assert both presence and absence across the live game-rule changes.
- **[review]** Open a Cooking Pot and compare the released recipe book's toggle, recipe selection, ingredient slots and result tooltip. The port's cooking and serving scenarios cover menu contents and persistence. The release recipe book and the food effect tooltips remain open on [#18](https://github.com/devmogged/moddedMC-rust/issues/18).

- **[auto]** The Cooking Pot run received bubble pops, the released steam sprites and the boiling sound while cooking rice. The Survival pot and skillet scenarios passed through restart. A separate drink and custard scenario verified effects and retained servings and containers through restart.
- **[auto]** The [enchanted skillet scenario](../tests/client/farmersdelight-skillet-sparks.txt) verifies the steam, Fire Aspect sparks and sizzling sound while cooking raw beef (#2830). The [empty heated Cooking Pot scenario](../tests/client/farmersdelight-empty-pot.txt) verifies bubbles, steam and boiling audio with no ingredients inserted; its screenshot shows both particle types above the pot.
- **[BLOCKED #2770]** The held skillet's released ingredient renderer, flipping animation and arm pose still need the companion presentation capability and a real-client scenario.

## Saints Dragons carrier hitboxes

- **[auto]** Run [the carrier geometry scenario](../tests/client/pack/saints-dragons-carrier-bounds.txt) with the Saints Dragons package and companion. It observes the adult and juvenile Atroxiia widths of 3.2 and 0.48 blocks and heights of 4.75 and 0.7125 blocks, plus the ordinary Ravager control. Both dragon centers should pick their carrier, and only the adult should be picked at the offset. The juvenile must pick at that offset after growth and after leaving and returning to tracking range. The [vanilla control](../tests/client/pack/entity-bounds-vanilla.txt) also checks block face, ray distance, misses and restoration of the debug state.
- **[review]** Capture the F3+B outlines for both sizes beside an ordinary Ravager in Java 26.3. Compare the dragon boxes to the 0.9.88 reference and confirm the ordinary Ravager keeps its vanilla outline. The [protocol fixture](../tests/scenarios/q-sd-client-carrier-hitbox.txt) exercises the underlying size updates.

The real-client geometry scenario passed 51/51 in merged #1938 (handoff on
#1512): adult 3.2 × 4.75, hatchling 0.48 × 0.7125, ordinary Ravager unchanged,
center and offset picks, growth and retracking after traveling 512 blocks.
The adult, hatchling and ordinary outlines were inspected on the no-original-assets
package. Original 0.9.88 model appearance remains separate from this verified
geometry; the fallback item-model warnings are tracked in #1936.

## Full-width runtime block states (issue #72)

- **[auto]** On a disposable test world, reserve runtime state ID 425,981 in `world/moddedmc/registry.dat` before first startup (`{"blocks":{},"states":{"test:removed{}":425981},"items":{}}`). Load Create and accept the resource pack. Verify that newly registered state IDs are above 425,981, but every chunk palette and block-update packet still uses valid Java 26.3 vanilla carrier IDs. Never seed an existing production world.
- **[review]** Place Cut Andesite Walls next to vanilla walls, slabs and panes. Check all connections, matching models, waterlogging, collision and drops. Leave and re-enter tracking range, then restart the server. The same custom state and model must return, with no vanilla carrier blocks visibly replacing it.
- **[review]** Repeat with a running Draconic Crucible in a separate Saints Dragons world. Confirm that its inputs, active recipe, display and resulting items survive restart. Test an independent Create kinetic add-on for stress, rotation and axis changes across restart.
- **[auto]** Open an unmodified existing vanilla world and an existing native-mod world without reseeding. Check that old blocks and properties are unchanged and that newly placed blocks persist normally.

Automated stock-protocol checks have passed for a live Create wall world (runtime IDs 425,982–454,040), a Saints Dragons Crucible world (425,982–426,029) and a separate native kinetic add-on (425,982–454,045), including restart, as described in [STATE-IDS.md](https://github.com/devmogged/moddedMC-rust/blob/775113bd1f91d048b1f580647cab7483f46c5588/docs/STATE-IDS.md). The packet regression checks carrier projection explicitly. These bot and codec checks are not a visual inspection with the official client; the manual appearance and frame-timing checks above remain distinct. Combined Create/New Age startup is also constrained by the independent finite vanilla model-carrier allocator, not the runtime ID width.

The [wide-state wall client scenario](../tests/client/create/wide-state-wall.txt) passed all 60 steps on 2026-12-04. The real 26.3 client loaded the required pack, resolved the exact Cut Andesite Wall display model before and after survival waterlogging, returned from outside tracking range, and resolved the model again after restart and reconnect. The server asserted the mixed wall/slab/pane states and exactly one custom display after waterlogging. All three framebuffer captures were inspected: the tall textured wall and its vanilla neighbors, water flowing from the low wall, and the retained waterlogged wall after restart; the render-error assertion passed. This covers the wall subset, not the remaining Crucible/add-on, existing-world, collision/drop or reference appearance comparisons.

The read-only [registry verifier](../tests/client/fixtures/wide-state/verify-registry.ps1) confirmed 29,758 unique Create states (425,982–455,739), including all 324 Cut Andesite Wall states, with the historical reservation unchanged. Registry SHA-256 `0F0A124F0910DBECF431B313041246A17858D86FF845EF0E84D7CAEB4F87BDF7`. Tested server `A2476671B18D9E9474B0482F16D833BE1DDAE7789BCE97B640B1ACA0E7999FCE`, runner `EDBE56B95F67E6AD8018A19F645EC7E6915EB91D2FF142F0E7780F3542F7C240`, Create MMC `6CFA045F36D1D8D4A72BEE90ED25283F3C7481C9F7C8A3819867B4D656D1B45B`, release asset jar `EF87FE5709F1BA1F5B8BB20A2925B5AFB4669E178FD6D8BF10C167759EEFE37A`. Report: W8 `cache/client-runs/w8-current-main-wide-state-wall-20261204-v5/863614c9cdf95d65ca59519a5919bbec/run-000001a23ff6c431-f451c634c1834ffaa599076157e03938/report.json`. This evidence is pinned to those artifacts, not subsequent main builds.

## Quark utility item rules (issue #2092)

- **[auto]** [Real-client furnace scenario](../tests/client/quark-utility-items.txt) passed all 48 steps on Java 26.3. Survival inventory clicks inserted a torch, the furnace reported 400 fuel ticks, the client saw one iron ingot, and the same output was visible after restart. Both framebuffer captures were inspected. The first shows raw iron above the burning fuel indicator and the second shows the saved ingot. Render checks passed. The server scenarios cover soul torch fuel, both composter paths and crafting remainders with the defaults and disabled settings.

Tested server SHA-256 `253CEDAB8B287EDAF7CC7F7729D4A56860D4F294C50E0494CBAA729724EAAA32`, harness `AE54ACBE434C2BDE8EE197CD98DD71F3C4AE75F0C7A1E86BAA5C0A4F20417AC7`, Quark MMC `CB60522B463D47F6377BDE26A30A3CC634A128F3E4622B8D3C468F18E1579C30`, release asset jar `BD7E38BC3EA20B9643B93868BFD1B0DAC7673974E7F698395A6183A9C8AF651B` and report `83FCFC507A8D5744E30411B19AF4EDF58FA3B8E46771C77331836566B92F998C`.

## Quark Abacus (issue #1026)

- **[auto]** [Highlight color](../tests/client/quark-abacus-highlight.txt) passed 45/45 real-client steps: configured ARGB `0xccff0080` reached the submitted outline, ordinary block selection retained its vanilla outline, and the configured color and saved anchor survived restart. [Default measurement regression](../tests/client/quark-abacus-measurement.txt) passed 132/132 steps with submitted `0x66000000`. All six screenshots inspected. W4 report SHA-256 values: custom `5E09D6F7427E9D5BC6AE7E3C87504F55CA3443EBF34842FC6E2B4E305D41E8B4`, default `9E67A7FEE393F61FC939EDF0167525D9C9EBA658138BEB599FCEF4E1CCE0C2FA`. Shared server `16103E480121285F09469FDD62D0920FB1F7CC2F771DB57BB3E6D8DDDCF4226D`, harness `02162EF6F6161A825F08A86BFB41A66D0EB0A5EA4F73B69DAF04D2FB4A93BF7C`, existing #2966 Quark archive `B4D9A47BB93545009971F4F6A57B52718C20A9D9F7701EAD064711A8ACF539A3` (server-side Abacus code unchanged). Companion build and 202 Java tests passed.

- **[auto]** [Server scenario](../tests/scenarios/quark-abacus.txt) passed released survival crafting, exact ingredient debit, coordinate and inclusive-distance messages, restart, independent stack markers, anchor clearing and item conservation.
- **[auto]** [Real-client scenario](../tests/client/quark-abacus-measurement.txt) passed 132/132 steps: actual block targets, live inclusive counts and released model variants, local/nonlocal model identity, three-axis path, effective reach of 2 and 8 blocks, noncolliding torch, entity interception, separate stacks, main/offhand precedence, 48 and 48+ boundary, second click, dimension transitions, disconnect clearing and reconnect with a saved anchor. No render errors. All three captures inspected: horizontal 3, three-axis 5 and capped 48+ with the corresponding bead positions and visible outlines. Report: W9 `cache/w9-1026-client-05/a5438ac845472ac41ca191b281e0e147/run-000001a2434e75ff-a9f3078c46d0452cb8cf56d7842f49af/report.json`. Tested server SHA-256 `AEEABD83F182724872E80C6B48AF723C966A9C00601AC5A02B0B31DEE9E9A0BF`, harness `617BB04CDD84D5525D93228CF7C3DDCBD2231F9250FF53C6B0A30A152DA1553E`, Quark archive `592EE9A6C3EEF913C538C4F86962D41300DB1DF911BBC805D2FE6FE2DA9696BC`, release asset jar `BD7E38BC3EA20B9643B93868BFD1B0DAC7673974E7F698395A6183A9C8AF651B`. The scenario explicitly enables player-data saving; no assumption of persistent inventory in a default disposable harness world.

## Full-stack native item particles (issue #1263)

- **[auto]** [Real-client scenario](../tests/client/host-item-stack-particles.txt) passed 30/30 steps: 64 actual vanilla salmon particles retained count 3 and custom name, and 64 native emerald-model particles retained count 7 and custom name despite the paper carrier. Both captures inspected: salmon fragments in the first and bright green emerald fragments alongside the remaining salmon fragments in the second. No render/reload errors. The [two-bot scenario](../tests/scenarios/host-item-stack-particles.txt) passed exact broadcast and private packet counts, count-zero directional motion, invalid request rejection, and source-stack conservation. Report: W9 `cache/w9-1263-client-01/aa13fa3dfbf92c3e3efcbf1e76a53158/run-000001a243b42ca8-331b896d985645b5b78e1f70378cb4f8/report.json`; bot log `run/w9-1263-bot-03/scenario.log`. Tested server SHA-256 `001F2B32BCA9AAEA313FD9D150B0CB09A821BF6D3E3CB420CD8A54F4C765A4C8`, harness `617BB04CDD84D5525D93228CF7C3DDCBD2231F9250FF53C6B0A30A152DA1553E`, fixture MMC `9EF9331A6BA818F27A2E8A4A96BC535EE732EBDEFF08B6AED142EB46FE4E5507`. This verifies the generic host capability; rolling-mill integration remains owned by #67.

## Ordered datapack resource stacks (issue #1269)

- **[auto]** [Real-client scenario](../tests/client/host-resource-stack.txt) passed 18/18 steps: a connected 26.3 client invoked the native probe from its actual chat screen before and after enabling a second datapack. Both exact-byte/pack-identity checks, legacy reads and listing, stale-generation rejection and the no-render-error assertion passed. No custom rendering is introduced by this interface. The [server scenario](../tests/scenarios/host-resource-stack.txt) also passed distinct probes after an explicit reload, reversed priority and disabling both packs. W9 archived reports: `cache/w9-1269-evidence/client-04.json`, `cache/w9-1269-evidence/client-04-server.log`, `cache/w9-1269-evidence/server-03.log`. Tested server SHA-256 `12033AE09C355B5B80E80F034587A700CB6619BC861EDF92264A169F61BA258D`, harness `617BB04CDD84D5525D93228CF7C3DDCBD2231F9250FF53C6B0A30A152DA1553E`, fixture MMC `A6DC1C69C90749FAD336E553AE70A3B7BA1C55B6D519E92670DAE9F66C0A2813`. This is the generic host capability, not CEI's consuming codec parity.

## Quark leaf carpets (issue #2092)

- **[auto]** [Java 26.3 leaf carpets](../tests/client/quark-leaf-carpets.txt) passed 61/61 steps with the released Quark 4.1-489 assets. The client walked across the carpet and both targeting probes passed before and after restart. The ray above the carpet hit the stone farther away, and the downward ray picked the thin top. All ten placed models, the spruce and birch block tints, and the mangrove item tint passed. The supporting smooth stone showed through the cutout in both inspected captures. [Carrier fix #2164](https://github.com/devmogged/moddedMC-rust/pull/2164)
- Tested server SHA-256 `D1A649C7496CC03ABDF38915041D57AC85F0A0AAADA74E3FFBF0784F5A3C1305`, harness `AE54ACBE434C2BDE8EE197CD98DD71F3C4AE75F0C7A1E86BAA5C0A4F20417AC7`, Quark MMC `03D593A4EF191643009B9339C7B06C965552FC1DEF67AB6E5D49870F3C62EB8B`, release jar `BD7E38BC3EA20B9643B93868BFD1B0DAC7673974E7F698395A6183A9C8AF651B` and report `895AABCCADAD2920DF23E93306A53286C322113C8D9F7D82FB2F3D377AADAEC7`. The report is `cache/sol-quark-reference/verified-logs/sol-quark-leaf-carpet-current-client.json`. Captures are under `cache/sol-quark-leaf-carpet-current-client`.

## Quark compressed blocks (issue #270; pending manual execution)

- **[review]** Use the Java 26.3 client with the matching companion and the local Quark 4.1-489 asset jar. Compare all 19 compressed block and inventory models against that release, particularly charcoal, glowberry sacks, blaze lantern and bonded leather.
- **[auto]** Placed-model and restart subset: [compressed-models](../tests/client/quark/compressed-models.txt) passed 81/81 real-client steps, with 40 exact non-missing model assertions (19 Quark blocks and a vanilla coal control, before and after restart), six baked quads per block, and no render errors. Both terrain-ready, HUD-free screenshots were inspected: all four rows of five textured blocks are visible before and after restart; lighting differs slightly. This verifies placed models, not inventory models, release UV parity, mining or crafting. Report: `cache/client-runs/w8-current-main-compressed-20261204-v3/3da85fe4d19a52d3c4247097cccce38b/run-000001a242933686-ab09c1b86e84435889c3dbc5a5cf13dd/report.json`. Pinned server SHA-256 `9545BF971CE730008A0F5AB15029DFE7398E606B8A369C6E4B17970A7502B457`, harness `75C85800728C528A9861847D0E7BF346FCBB5A2F808B11D016B935F9C80304AF`, Quark archive `FA8B591DBF52848BEA8258D306D0A8DFCB5890EC8D148A5F01163E25FD393B23`, release asset jar `BD7E38BC3EA20B9643B93868BFD1B0DAC7673974E7F698395A6183A9C8AF651B`. Input manifest beside the run root; branch source HEAD at run start `67adce2e3` plus the scenario camera correction.
- **[auto]** [Charcoal compression](../tests/client/quark/compressed-crafting.txt) passed all 104 real-client steps: nine charcoal in the crafting grid produced one Charcoal Block, then the same crafted block produced nine charcoal. Exact client grid/cursor/hotbar counts and server inventory queries confirmed conservation. Both crafting screenshots were reviewed and no render errors were reported. This is the representative recipe subset, not an inventory-model comparison for all 19 blocks.
- **[review]** Place sugar cane, cactus, chorus fruit and stick blocks against top, east and north faces. Expect the three axis textures, full cube collision, wood sound and orientation to persist across restart. The unverified placement and eleven vertical-plank crafting drafts remain on `feat/client-checks-followup-1038`; do not count them as passes.
- **[review]** Mine charcoal with a pickaxe and compare block drops, tool requirement and break sound. Check the fruit crates, sacks, bonded leather and rabbit hide with their release mining tools. Bot verified representative crafting, placement, loot and restart. The live properties scenario also verifies all three fuel times, guaranteed composting and rejected items, persistent fire, lava ignition, and adjacent propagated light. Check the furnace/composter UI, actual flame rendering, glowberry/blaze appearance and sounds on the official client. Per-block module configuration remains pending.

## Quark vertical planks (issue #270; pending manual execution)

- **[review]** Craft three vertical planks from a column of three ordinary planks and revert one vertical plank to its ordinary counterpart. Repeat for all eleven vanilla wood types from Quark 4.1-489. Compare inventory and placed textures against the release, mine with an axe, and verify full-block collision and persistence after reconnect/restart. Check crimson and warped fire behavior separately; automated checks confirm nine 300-tick fuels, both Nether fuel exclusions, lava ignition controls and persistence. The ancient, azalea and blossom variants depend on unported woodsets.

## Quark utility recipes (issue #2092)

- **[review]** Better stone tools: compare all five recipes and recipe-book unlock on join. Craft with mixed release materials (including flint, sandstone, calcite, limestone, jasper, shale and permafrost); infested cobblestone and dirt must fail without losing inputs. Fresh bot scenario verified all five tools, seven alternative materials, both rejected controls, vanilla cobblestone and restart. Real-client recipe-book presentation remains pending.
- **[auto]** [Tag subtraction](../tests/client/host-tag-subtraction.txt) (#1012): Java 26.3 run `000001a253e795d4-bf270b27616d4eb19a8b0d339ca88236` passed all 133 steps, including five recipe unlocks, nested item/block log subtraction, ordered wool membership before and after reconnect, block predicates, advancement rejection/award, successful prismarine shovel crafting and rejected infested cobblestone with input conservation, strict render diagnostics and clean shutdown. Both screenshots from this run were inspected: the prismarine grid displays a stone shovel, the infested grid displays no output. Supply the exact `assets/quark/models/tiny_potato/{base,default,angry,halloween}.json` and `assets/quark/textures/block/tiny_potato/{default,angry,halloween}.png` from the SHA-1-verified Quark 4.1-489 JAR locally through `pack-mod.ps1 -AssetPack` to avoid asset warnings. Tested source `687e548806` (includes #2590 host compatibility), engine `ebb817fa9`; server SHA-256 `A815BF7BEB7FCE60B391BD51A53DC5834F05FFADB179459F8C9B0DEE8F85A8EF`, Quark MMC `AA8DF27385960AA166F33CD01F7DA4B88A796B6F66C662F29CD4016173EB159F`, report `C644F375EAE04EC2265C5A8120C3AFB4EFB0DC97EF591EE30D5D8274A3A70761`. Headless scenario passed on the same artifacts. Reports under `cache/tag-subtraction-1012/client-runs/` and `run/tag-subtraction-1012-integrated/`.

- **[auto]** The [survival recipe scenario](../tests/scenarios/quark-utility-recipes.txt) verified five recipe unlocks, bent bread, log sticks, a coral fan dye, a dispenser upgrade and a chest boat. It also verified furnace outputs and cooking progress across restart. The Quark MMC SHA-256 was `E81809E23FF9D0EA37F0428D5F3E5A8961E33812E681778FCADD2DD0BC31DA1A` on engine tree `b60582fa37cb`. All 28 advancement files matched the Quark 4.1-489 jar byte for byte.

- **[auto]** The [Java 26.3 scenario](../tests/client/quark-utility-recipes.txt) passed all 31 steps with the same package as the survival scenario. The capture shows the open crafting recipe book. The survival player had the bread and sticks unlocks before and after restart. Report SHA-256 `3AE19A15264C07A0970DD3906BC10175E9CACFAB7BE475B93EC6842FD7FB016D`. Selecting individual entries through the recipe book remains unverified.

## Quark vanilla stone families (issue #270; pending manual execution)

- **[review]** Craft granite, diorite and andesite bricks, their slabs, stairs, walls, chiseled blocks and pillars. Use both raw and polished inputs in a stonecutter and confirm the released outputs and quantities. Place pillars on each axis; place slabs on top/bottom faces, merge wet halves, and verify two drops. Compare stair straight/inner/outer corners, upside-down shapes, mixed vanilla connections, and wall posts, low/tall arms and pane connections against Quark 4.1-489. Check waterlogging, collision, textures, UV rotations, map colors, sounds and restart. The bot validates representative crafting, three-axis placement, slab/stair/wall behavior, drops and stock-protocol wall display presence; stonecutter selection and remaining interaction/appearance checks are pending.
- **[auto]** Native model/state and restart subset: [vanilla-stone-families](../tests/client/quark/vanilla-stone-families.txt) passed all 278 steps on real Java 26.3 with engine tree `4b37bb0e192b`, Quark pack SHA-256 `7AE38E195E9E095C3FBC667BB372BCFEED0AA4A3BD77EE37665E612E4024E3DD` and the released 4.1-489 asset jar. All 12 screenshots reviewed: textured bricks, chiseled blocks, three pillar axes, bottom/top/double slabs, stairs and connected wall models remain visible after restart. The lighting changes after restart and water spreads across the shape row, so this is not a pixel baseline or a claim of complete original-client parity. Report: `cache/client-runs/w8-stone-display-assets-4b37-v3-report.json` in W8's worktree; fixture uses console provisioning, not survival placement.

- Reconnect regression (#1951): the byte-identical stone-family scenario passed 278/278 again with companion fix `92094bb39`, warm reconnect 3.115 s and initial join 11.057 s. All 12 captures reviewed; textured models persisted, with the same lighting and water limitations above. Server SHA-256 `7F8CE28172BE764AD70E0577F0FB0DF01A29490D05E3462B9C0509B7508AF216`, harness `9FF237AC10C2ED2A84D058617CE17B6A7CE4DF165396E2C462220A3DF13F40E9`, Quark `7641C9EF1C53DE2F7A010B9D1C42DCD6E39B21A44625FBD33CFA9C53A11D9DA4`, companion `E3DE228311B82890C69AD089F84E9F705C8B0B6E95636EEA4F6FBCD2DB3FFD6E`, release assets as above. Report: `cache/client-runs/w8-current-main-reconnect-1951-vanilla-stone-v4/392e291d270278a2d93525812f1b3e10/run-000001a242c58c3d-b865dcc5380f4d61af21c99bf88fc467/report.json`. Server intentionally held constant to isolate the companion fix.

## Quark calcite and dripstone (issue #270; pending manual execution)

- **[review]** Craft the polished blocks from the vanilla raw material and craft their bricks, chiseled blocks and pillars. Check the raw, polished and brick slabs and stairs, and raw/brick walls. Compare stonecutter choices with Quark 4.1-489, raw double-slab textures with vanilla calcite/dripstone, and the original mining speed, sound and map colors. Place and merge slabs, waterlog stairs, connect walls to vanilla neighbors, and place pillars horizontally and vertically. Restart and confirm their states and models persist. Representative crafting, shape behavior and restart passed via the protocol bot; real-client visuals and stonecutter UI remain pending.

- **[auto]** [calcite-dripstone](../tests/client/quark/calcite-dripstone.txt) passed all 317 real-client steps on engine `4b37bb0e192b`, using the same Quark 4.1-489 fixture and asset jar as the preceding stone-family run. Exact model/state assertions and restart passed. All 12 screenshots reviewed: bricks, pillars, half slabs, stairs and walls visibly retain their textures; raw calcite and dripstone double slabs appear near-black despite correct model IDs and particle sprites, before and after restart (#1388). Appearance acceptance therefore remains incomplete. Report: `cache/client-runs/w8-calcite-dry-camera-4b37-v2-report.json` in W8's worktree. Stonecutter UI, placement, mining, sounds and source comparison remain separate checks.

## Quark limestone, jasper and shale (issue #270; pending manual execution)

- **[review]** Buy each raw material from a journeyman mason. Craft polished blocks, bricks, chiseled bricks, pillars, slabs, stairs and walls; compare stonecutter results, texture alignment, collision, mining speed, sound and map colors against Quark 4.1-489. Merge slabs and recover two items, place upside-down wet stairs, connect walls to vanilla walls and full blocks, and place pillars on three axes. Restart and check retained states and appearance. Representative crafting, shape placement, drops, wall display and restart passed via the protocol bot. Natural deposits (#302), Myalite tint (#304), vertical slabs (#293) and placed client models and stonecutter UI remain pending.

- **[auto]** [Journeyman mason trades](../tests/client/quark/mason-trades.txt) passed 116/116 Java 26.3 steps. The survival player completed one trade in each row of the narrowed pool, including its control bread offer. Inventory counts and all seven offer uses persisted across restart. The merchant capture shows the six Quark offers with distinct stone icons and the released quantities. The default and disabled headless scenarios verified offer data, the control offer, and restart in the default case.
- Tested server SHA-256 `9980E50CF52C9981420DFA91DB2B00079B12BF1EE517F392DDFD5B176EE9D85F`, Quark MMC `40BC8A9297F85600A76E7009C782D23C319A611591A5D29D418554135C9D5C05` and report `ADF0326FF73BE85FE1F0A78CE3579C62015E551829C435A3D71002A986152882`. Report and capture are under `cache/sol-quark-mason-client-03` in the Sol Quark worktree.

## Quark raw metal bricks (issue #270; pending manual execution)

- **[review]** In survival, craft iron, gold and copper brick blocks from four corresponding raw storage blocks and reverse each brick into nine raw ores. Compare slab/stair/wall crafting and stonecutter choices, textures, sounds, map colors and mining speed with Quark 4.1-489. Check harvest with wooden, stone and iron pickaxes (gold requires iron; copper and iron require stone), merge slabs and recover two, waterlog stairs, connect walls to vanilla blocks, and restart. Smelt and blast each full brick with release cooking times and XP, including restart midway. Bot verifies representative crafting, shape/drop behavior, tool-tag membership and furnace progress; actual client visuals, harvest/tool timing, XP and stonecutter UI remain pending. Vertical slabs depend on #293.

## Quark soul sandstone (issue #270; pending manual execution)

- **[review]** Craft soul sandstone from soul sand, cut and chiseled variants, bricks from cut blocks, and smelt smooth soul sandstone. Compare the released slab/stair/wall and stonecutter outputs, textures, sounds, hardness, map colors and XP. Merge and mine two cut slabs, place wet upside-down smooth stairs and connect brick walls to mixed vanilla neighbors. Restart midway through smelting and check shape persistence and final output. Bot verifies representative recipes, shapes, drops and restart; official-client visuals/stonecutter UI, mining speed and XP remain pending. Vertical slabs depend on #293.

## Quark more brick types (issue #270; pending manual execution)

- **[review]** Craft all eight brick families, including the cobblestone-dependent dirt, blackstone and netherrack recipes, both mossy conversions, and nether bricks plus warped wart block. Compare slab/stair/wall outputs, stonecutter selection, map colors, sounds, collision and textures against Quark 4.1-489. Merge slabs, check two drops, waterlog upside-down stairs, connect mixed walls and restart. Compare shovel and pickaxe harvest for dirt full blocks and shapes: the host currently incorrectly inherits the pickaxe tag on stone-carrier dirt shapes (#317); full blocks match shovel only. Bot verifies representative crafting, shape/drop behavior, intended shovel membership and restart. Vertical slabs depend on #293; official-client checks remain pending.

## Quark terracotta shingles (issue #270; pending manual execution)

- **[review]** Craft uncolored and all sixteen dyed terracotta shingles from the corresponding terracotta, and dye eight uncolored shingles with each dye. Compare slab and stair crafting, stonecutter results, roof textures, UV alignment, collision, mining speed, sounds and map colors against Quark 4.1-489. Merge slabs and recover two items, place wet upside-down and mixed vanilla stair corners, then restart and check the states. The protocol bot verifies representative crafting, dyeing, shape placement, drops and restart; official-client visuals, stonecutter UI and harvest timing remain pending. Vertical slabs require #293.

## Quark industrial iron plates (issue #270; pending manual execution)

- **[review]** Craft 24 plates from eight ingots, 24 rusty plates from ingots and a water bucket, or eight rusty plates from eight plates and a water bucket. Verify the empty-bucket remainder. Craft slabs, stairs and pillars; compare stonecutter selections, textures, hardness, map colors, mining tool tiers and metal sounds with the original release. Place pillars on all three axes, merge slabs and recover two, waterlog upside-down stairs and restart. Bot verified representative crafting, bucket remainder, orientation, shape placement, loot and persistence. Official-client UI, visual and mining/sound checks remain pending; vertical slabs need #293, carrier tag parity #317, and iron ladders are a separate slice.

## Quark variant ladders (issue #2092)

- **[auto]** [Real-client ladder scenario](../tests/client/quark-ladders.txt) passed all 83 steps on Java 26.3. The required release pack loaded, the eleven production Quark ladder models resolved, and the vanilla ladder provided a control. The client climbed the warped ladder in survival. The server checked that an unsupported ladder broke after restart. All three captures were inspected. Two show the full row of textured ladders and the warped ladder column before and after restart. The angled capture shows water at the backing blocks with the exact rotated model assertions recorded in the report.

Tested server SHA-256 `253CEDAB8B287EDAF7CC7F7729D4A56860D4F294C50E0494CBAA729724EAAA32`, harness `AE54ACBE434C2BDE8EE197CD98DD71F3C4AE75F0C7A1E86BAA5C0A4F20417AC7`, Quark MMC `F4DC633B7807F714085B94FABBD8C159340944195991189FA7309AC9D883ACAD` and report `6BAEE6CB21B4094745330A6228806083C20820CB55F26E279B92F6FDAAF33C3F`. Material-specific audio and item model parity remain separate checks.

## Quark Duskbound blocks (issue #270; pending manual execution)

- **[review]** With Spiral Spires disabled, craft 16 Duskbound blocks from eight Purpur and one obsidian; craft four lanterns from eight Duskbound blocks and one ender pearl. Compare the slab and stair crafting/stonecutter choices, appearance, hardness, mining, collision, sounds and map colors with Quark 4.1-489. Check lantern light level 15 and adjacent light propagation, merge slabs and recover two, waterlog upside-down stairs and restart. The bot verifies representative crafting, placement, loot and persistence. Real-client appearance, light measurement and stonecutter UI are pending. The enabled-Spiral-Spires Myalite recipe and module flags remain unimplemented; vertical slabs need #293.

## Quark more mud blocks (issue #270; pending manual execution)

- **[review]** Craft carved mud bricks, pillars and lattice using the released recipes; check all three stonecutter outputs, pillar axes, and mud-brick sound, mining speed, tool tier and map color. Place lattice in air and water, fill and drain it using buckets, check full collision, cutout texture, adjacent face culling, light/skylight and fluid overlays, then restart. Bot verified crafting, axes, waterlogged placement, bucket conservation, loot and persistence; official-client visual and light checks remain pending.

## Quark Midori (issue #270; pending manual execution)

- **[review]** Smelt moss into moss paste (200 ticks, one XP per item), including restart mid-cook. Craft four blocks from four paste, then slabs, stairs and pillars; compare stonecutter results, map color, mining, note-block instrument and models with Quark 4.1-489. Place pillars on three axes, merge slabs and recover two, waterlog stairs and restart. Bot verified furnace output and extraction, representative crafting, placement, loot, moss-paste composting versus retained Midori blocks, and persistence. Official-client visuals, XP, compost feedback and stonecutter UI remain pending; vertical slabs need #293.

## Quark vanilla-derived vertical slabs (issue #270; pending manual execution)

- **[review]** Craft and reverse stone, wood, tuff and copper vertical slabs; compare all 59 inventory icons, textures, rotations, mining tools, sounds, and stonecutter choices with Quark 4.1-489. Place each orientation from all six clicked faces using local hit positions, merge wet and dry halves, reject blocked placements, and check half-block collision and bucket water conservation. Break single and double slabs; verify one and two drops. Wax, scrape and age copper while preserving orientation and waterlogging. Check 150-tick wooden fuel and fire immunity for Nether woods. Reconnect/restart. Headless crafting, placements, merges, buckets, full-face connections, copper and loot passed; perpendicular connections/configuration require #943. Official-client presentation and timing are pending.

## Quark-parent vertical slabs (issue #270; pending manual execution)

- **[review]** Compare all 57 new vertical variants against their original horizontal parents: crafting/revert, stonecutter, icon and model, placement axes, wet halves and doubles, collision, sounds, map color, mining and two-item double drops. Check granite bricks, all shingle colors, iron plates, dirt bricks and thatch; compare dry thatch combustion and wet survival. Reconnect and restart. The headless custom scenario passed representative crafting, orientation, drops, tags, fire and persistence; the vanilla slab regression also passed. Remaining carrier mining-tag isolation (#317), perpendicular connections (#943), unregistered parents and module configuration are not covered by this slice.

## Quark paper lanterns (issue #270; pending manual execution)

- **[review]** Craft a lantern from six paper, two bamboo and a glowstone dust; decorate with a sapling. Place singly and stacked, compare the paper textures, post/body collision, light level 15 and propagation, axe mining, bass note, snow map color and sound against Quark 4.1-489. Check drops and restart. Bot verified both recipes, placement, loot and persistence; generated pack includes the two exact collision boxes. Fire behavior is registered through #279; compare ignition, spread and combustion timing, and official-client visuals and light.

## Quark paper walls (issue #270; pending manual execution)

- **[review]** Supply the released Quark jar, Create jar if present, and matching 26.3 Java client jar in MODDEDMC_ASSET_JARS. Craft all three paper walls, place every connected mask singly and with mixed paper, glass panes, iron bars, Create panes and solid blocks. Verify reciprocal connections, waterlogging, axe mining, drops, collision, texture seams and rotational UVs, shading and reconnect/restart. Compare the cutout layer with the released mod and compare dry ignition/combustion and wet survival. Protocol scenarios verified all masks, display IDs, mixed connections, crafting, loot and persistence; generated composite geometry was inspected, but real-client rendering and collision remain pending.

## Quark celebratory lamps (issue #270; checkpoint, pending manual execution)

- **[review]** Craft three Stone Lamps from six stone, two glass and a torch; repeat with stone bricks. Compare the original textures, full cube collision, stone sounds, stone map color, pickaxe harvest, note-block instrument and piston behavior. Compare default light level 15 and propagation during day/night and after restart. Restart with `config/quark/celebratory-lamps.json` set to `{"lightLevel":14}` and then `{"lightLevel":0}`; expect dimmer and no emission from both blocks. With advanced tooltips enabled, expect the original anniversary line (pending). The bot verifies recipes, conservation, placement, tags, loot, persistence and enclosed brightness 14 by default, 13 at level 14 and 0 at level 0; it does not verify client rendering or tooltip behavior.

## Quark variant bookshelves (issue #270; pending manual execution)

- **[review]** Craft every non-oak vanilla wood bookshelf from six matching planks and three books; verify the exact wood texture and sound, axe mining, wood map color, full cube collision and three book drops, then repeat with Silk Touch for one intact shelf. Craft a lectern from each variant. Arrange fifteen mixed shelves around an enchanting table with a one-block air gap and check for the same level-30 offer as fifteen vanilla shelves; interrupt the air gap and compare the resulting offer. Check crimson/warped fire immunity and other woods' fire behavior, reconnect and restart. The bot verifies representative crafting, ingredient conservation, tags, loot and persistence, not actual enchanting offers or visuals. Generic vanilla recipe suppression (#376), exact fire behavior (#279), oak name/config and Quark woodset variants remain pending.

## Quark bamboo mats (issue #270; checkpoint, pending manual execution)

- **[review]** Craft two Bamboo Mat Blocks from four sticks/five bamboo and four Bamboo Mats from two blocks; compare the four horizontal orientations and steep-down borderless model with Quark 4.1-489. Place adjacent mats facing the same and opposite directions, including both possible neighbors; compare border pairing, top/side textures and UV rotations. Test full cube and 1/16-height carpet collision, bamboo sounds, yellow map color, axe mining, normal loot, support removal, piston destruction and restart. Check full-mat skylight/face support and nonconducting redstone behavior (#388), unsupported carpet placement rejection with no item consumption (#389), and fire/lava behavior (registered through #279). The bot verifies representative recipes, orientation, loot, support removal, pistons and persistence; real-client collision and exact host predicates remain pending.
## Quark map washing (issue #270; checkpoint, pending manual execution)

- **[review]** In survival and creative, right-click a water cauldron with a stack of filled maps, including named maps and maps with custom data. Expect the entire stack replaced with plain blank maps of the same count, exactly one layer consumed, and matching hand animation. Repeat in the offhand, sneak-use, and on empty, lava and powder-snow cauldrons; compare the original's behavior and save/rejoin. Check simultaneous clicks and a nearby sculk sensor after #397; runtime checks cover the ordinary interactions, not atomic last-layer transition or vibration emission.
## Quark renewable spore blossoms (issue #270; checkpoint, pending manual execution)

- **[review]** Use bone meal on a hanging spore blossom in survival and creative, from either hand. Expect one meal consumed on every survival attempt at positive chance, no creative consumption, the original blossom unchanged, and a chance of one dropped blossom. Compare drop jitter, growth particles, sound and hand animation against 4.1-489. Restart with the per-module chance set to 0 or 1; verify disabled and guaranteed behavior. At the default 0.2, compare a large sample rather than a single outcome. Headless scenarios now cover default consumption, guaranteed and disabled branches, both hands, creative, two dispenser pulses with exact debit, disabled dispenser retention and restart. Native growth feedback is used through #398; compare client feedback and sculk vibration (#397).
## Quark framed glass cubes (issue #270; pending manual execution)

- **[review]** Craft eight clear framed glass from four iron and four colorless glass, then dye eight clear blocks with each of the sixteen colors. Compare item and placed models with 4.1-489; place adjacent same and different colors and check cutout/translucent layers, internal faces, fluid overlays, skylight, collision, map color, mining speed, glass sounds and drops without Silk Touch. Reconnect and restart. Protocol tests cover clear/red crafting, conservation, placement, loot, vanilla tag membership and distinct persistent displays. Exact render semantics (#400), custom tag command resolution (#399) and official-client validation remain pending.
## Quark glass shards and dirty glass (issue #270; pending manual execution)

- **[review]** Compare all 18 shard inventory models and stack behavior. Break clear and stained vanilla glass normally, with Fortune and Silk Touch; compare shard counts and explosion drops with the release. Craft four identical shards into their corresponding glass and four mixed shards into dirty glass; verify the Polymorph chooser does not offer a second recipe for identical shards. Place dirty glass, compare color, translucency, internal faces, collision, sound and map appearance, then restart and confirm shard inventory and placed glass persist. Bot verified representative uniform/mixed recipes, vanilla and dirty glass loot, overlapping datapacks and persistence (#408); explosion drops and visual checks remain manual. Exact rendering #400 and the dirty glass beacon multiplier #409 remain outstanding.

## Quark framed and dirty glass panes (issue #270; pending manual execution)

- **[review]** Supply the Quark 4.1-489 and Java 26.3 client jars to the asset loader. Craft 16 panes from six matching cubes, and dye eight clear framed panes with each of the sixteen dyes. Compare all 18 inventory models and all 16 connection masks, including adjacent different colors, vanilla panes, iron bars, paper walls and solid blocks. Waterlog panes, compare collision, transparency, internal faces, fluid overlays, sound, mining, and normal versus Silk Touch drops. Remove neighbors, leave tracking range, reconnect and restart. Framed panes drop themselves normally; dirty panes require Silk Touch. Headless checks cover representative recipes, conservation, mixed reciprocal connections, waterlogging, display masks, drops and persistence; exact render layers and face culling (#400), beacon behavior (#409), and official-client validation remain pending. The released silica subtag is present, but direct command lookup is blocked by #399.

## Quark sturdy stone (issues #270 and #351; pending manual execution)

- **[review]** Compress nine cobblestone into Sturdy Stone, then uncompress it; compare the block's model, stone sound, mining duration, wooden-pickaxe drops and resistance to explosions with Quark 4.1-489. Place it in front of a powered ordinary piston and behind an extended sticky-piston head, then repeat with lodestone, obsidian and ordinary stone. The three immovable blocks must remain in place while stone moves normally. Repeat after restarting the server. The protocol scenario verifies crafting, loot, survival placement, both piston directions and persistence; actual client visuals, sound, mining duration and blast resistance remain unchecked.

## Quark thatch (issue #270; pending manual execution)

- **[review]** Craft four thatch from four wheat and reverse them, craft slabs and stairs, place and merge slabs and recover two, waterlog upside-down stairs and restart. Compare the release textures, UV orientation, grass sound, yellow map color, hardness and hoe mining. Drop a survival player from the same height onto a full block (default 0.5 multiplier), a double slab, top stair and stone; repeat with `config/quark/thatch.json` set to 0 and 1, after restart. Bot verified all three configured landing multipliers with actual mobs, safe falls and unchanged slab/stair/stone controls, alongside recipes, drops, waterlogging, fire, compost and persistence. Check player damage feedback, fall sound, flame rendering, composter UI, client appearance and tool-tag isolation (#317).

## Quark Duskbound blocks (issues #2092 and #2166)

- **[auto]** [Java 26.3 Duskbound scenario](../tests/client/quark/duskbound.txt) passed 50/50 steps with the Quark 4.1-489 jar. The block, lantern, slabs and stair retained their placed models across restart. The lantern lit the surrounding floor at night. Captures show a single lantern face and its changing green center. The generated pack includes the release's animation metadata byte for byte.
- Tested server SHA-256 `448130D6493A8CA457CDC7BA9DDD74DBB5B11FE587A582C6F6ECE843D0EC921C`, Quark MMC `E81809E23FF9D0EA37F0428D5F3E5A8961E33812E681778FCADD2DD0BC31DA1A`, report `A7F27A0DB152E39ADD9D420EB9BEEBB7239A8A5F365A494D202942BDEF02874D`. Report and captures are under `cache/sol-quark-duskbound-client-fixed-01` in the Sol Quark worktree.
- [Survival scenario](../tests/scenarios/quark-duskbound.txt) verified crafting, placement, drops and restart. The primary recipe depends on the Spiral Spires port.

## Quark Endermosh record (issue #2092)

- **[auto]** The [survival scenario](../tests/scenarios/quark-endermosh-loot.txt) found one disc beside vanilla treasure in a seed-3 End City chest. The disc remained in the survival player's inventory across restart, and a second unopened chest generated the same loot after restart. The [disabled scenario](../tests/scenarios/quark-endermosh-loot-disabled.txt) retained ordinary treasure. Existing bot coverage also checks insertion, comparator strength 14 and ejection after restart.

- **[auto]** The [Java 26.3 scenario](../tests/client/quark-endermosh.txt) passed all 31 steps. The player read the translated tooltip, moved the disc from the chest to the hotbar and played it. The client observed `quark:music.endermosh`, and the inspected capture shows “Now Playing: Kain Vinosec - Endermosh.” Quark MMC SHA-256 `DE19803C170D0AE9342AB826C09D6B395B81F363BEFD34598655FA0139D0CF49`. Report SHA-256 `E7376F798E2F60B3CEF2C47E430B98CC12A72CED0AD0D512BCC3CB1C3008B1B8`.

- **[review]** Compare the record icon, rarity, nonstacking limit and full 189.4-second track with Quark 4.1-489. Optional dragon-fight music remains unimplemented.

## Quark auto-walk (issue #2092)

- **[auto]** [Java 26.3 auto-walk](../tests/client/quark/auto-walk.txt) passed 40/40 steps. The action was unbound on first login. The survival player bound it, cleared a one-block obstacle with auto-jump, stopped with the toggle and with manual forward, and rejoined with the binding saved and walking idle. The inspected captures show the Auto-Walking label while active and its removal after cancellation.
- Tested Quark MMC SHA-256 `FD5DAA9DA05800811A9677A19737D41B19BE210A3F51CB93C938743AAADBFDC2`, server `D1A649C7496CC03ABDF38915041D57AC85F0A0AAADA74E3FFBF0784F5A3C1305`, and report `8A1C30401A8939C25C5DFA97CE6F3F57C89516AE9E1F0950126133273EFE516B`. Report and captures are under `cache/sol-quark-auto-walk-client-03` and `cache/sol-quark-reference/verified-logs`.

## Quark permafrost (issue #270; pending manual execution)

- **[review]** Compare raw permafrost, bricks and both slab/stair/wall families against Quark 4.1-489. Craft four bricks from four raw blocks, six slabs from three raw blocks, stairs and walls; use the stonecutter and compare every recipe. Place and merge slabs, waterlog top stairs, connect walls to vanilla walls and solid blocks, mine with wooden pickaxes and bare hands, and compare light-blue map color, models, stone sound, hardness 1.5 and resistance 10. Restart and repeat. Headless scenario verifies representative crafting, loot, placement, tags, connections and persistence. Natural frozen-peaks generation is not implemented (#302); vertical slabs need #293.

## Create logistics (issue #70; pending)

- **[review]** Place each package style on a floor, wall and underside. Check the release
  size, display orientation, face offset and gravity. Restart before picking
  it up; the model should reappear once and the empty clicked hand should
  receive exactly the same addressed package. Both occupied hands should prevent
  pickup. The [physical package real-client fixture](../tests/client/create-logistics-physical-package.txt)
  passes 107/107 on `dea649b50d`, including actual main/offhand input,
  occupied-hand rejection, exact contents, pickup sounds, vanilla Interaction
  control and restart. Three captures inspected: placed box, offhand recovery
  with retained sticks and reconnect. Exact staged archive and headless
  pickup/throw evidence are recorded in `docs/ws/create-gaps.md`.
  Charge and release a package in the air, then retrieve it after
  collision and restart. Check the partial/full charge range and short-charge
  cancellation; the released bow animation needs host support (#418).
  Damage, all-style geometry and entity collision parity remain pending.
  Put a package in water and a waterlogged block; check the package disappears
  and its original contents drop once. The release's pop particles/sound
  and spawn-egg behavior on destruction pass the earlier candidate's
  [water fixture](../tests/client/create-logistics-package-water.txt) (59/59)
  and [egg spill fixture](../tests/client/create-logistics-package-destroy-eggs.txt)
  (72/72): exact single particle/pop, surviving pig, Peaceful rejection,
  retained drops and exact recovery across restart. Five captures inspected.
  Isolated landing candidate `0a07b730b3` repeated both fixtures (59/59 and
  72/72), with all five captures inspected and all three headless restart
  scenarios passing on the same verified archive. Sneak-opening
  [real-client scenario](../tests/client/create-logistics-package-eggs.txt)
  passes 70/70 on the earlier candidate: one pig, rejected zombie spawn,
  exact retained items, two pop sounds, ten particles of each exact package
  model/sprite and restart. Three inspected screenshots show the pig and
  retained eggs and diamonds. Isolated opening slice also passes 70/70 on
  the same strict fixture with all three captures inspected; exact-archive
  headless fresh/restart scenario passed after correcting staging (#2533).

- **[review]** Put a hopper below a Packager and a chute below a Re-Packager. Expect the
  finished package to transfer intact only after the outward animation, with
  its address and payload unchanged. Repeat after restart and with a full
  receiving inventory. Compare the released animation in a real client.
  Packager/Re-Packager hatch, tray and package projection now follows the
  release animation curves and reconstructs transient displays from saved
  block data. Headless lifecycle scenario passed; graphical fixture
  [packager visuals](../tests/client/create-logistics-packager-visuals.txt)
  checks actual redstone output, partial models, sounds, restart and cleanup.
  Corrected outward fixture passed 93/93 actual-client steps, including
  both timed sounds, exact package extraction, restart and display cleanup.
  Inspected captures show moving/settled package projection but near-black
  machine bodies in daylight; visual acceptance remains open (#1978, #2014).
  [Strict lighting fixture](../tests/client/create-logistics-packager-lighting.txt)
  verifies the actual exterior-light marker and extracted skylight of each
  part and body. The independent mod-part diagnostic passed 48/48: hatch and
  tray sample 15 in daylight, 0 enclosed, 15 after reopening and restart.
  The integrated host carrying #2014 and recipe discovery now passes the full
  fixture 55/55, repeated on the rebuilt current-base archive: body, hatch and
  tray extract skylight 15 in daylight, 0 enclosed, and 15 after reopening
  and restart. Both captured frames show textured machine geometry. Refreshed
  outward (93/93) and inward (68/68) real-client scenarios also pass on the
  same rebuilt archive. The inward active frame clearly shows the package,
  open hatch and tray; the outward camera shows lit frames and the retained
  Re-Packager box, with adjacent chests partly obscuring the moving box.
  Exact release reference-video comparison remains separate.

- **[review]** Place Packagers facing a chest from each of the six directions and power them.
  Expect the correct model orientation, a package appearing at the front after
  the packaging animation, and pickup preserving the contained stacks.
- **[review]** Use an addressed package on a second Packager with a destination chest.
  Expect the inward animation, the original item components and counts in the
  chest, and no duplicate package. Restart before pickup and repeat.
  Dedicated [inward animation fixture](../tests/client/create-logistics-packager-inward.txt)
  exercises survival interaction, the visible inserted box, exact payload,
  both sounds, settled display state and restart. Actual client passed 68/68
  steps, including exact diamond/emerald payload and no duplicate package.
  Inspected active/restart captures still show a near-black machine body.
- **[auto]** Send fragmented orders through a Re-Packager. Expect incomplete orders to remain
  in the input chest, completed orders to emerge in packages with their original
  destination, and recipe packages to preserve their grid layout.
- **[review]** Place a Frogport and each dyed Postbox. Check the released models, horizontal
  facing and Postbox waterlogging. Open the 18-slot inventory: packages can move
  in either direction by hand, ordinary items cannot, and closing and reopening
  retains the complete payload. Restart and repeat.
  With two viewers of a Postbox, check the open model persists until the last
  closes, and listen for barrel open/close sounds. Restart with a menu open:
  the Postbox should close and retain its exact packages. The block-state,
  inventory and sound-packet assertions passed. The single-viewer
  [real-client fixture](../tests/client/create-logistics-postbox-manual.txt)
  verifies ordinary shift-click, stone rejection, exact package recovery,
  and one barrel sound per transition. Multiple-viewer client checks remain.
  The [populated-inventory pickup regression](../tests/client/create-logistics-postbox-pickup.txt)
  passed 90/90 real-client steps: pickup and return through the cursor,
  rejection of ordinary stone, and exact package and stone recovery after
  restart with player persistence enabled (#1455). The generic inventory
  screen remains a fallback for the released Postbox UI.
  On the Postbox, observe the flag raise and wiggle when a package is inserted,
  lower when emptied, and recover from restart without duplicate displays.
  Listen for the assemble/disassemble sounds and check that loaded train mail
  exchanges emit green particles. Server-side flag positions and cleanup pass
  the restart scenario. The exterior-lighting fixture passed 111/111:
  raised/lowered flag, exact package contents, restart, cleanup, sound counts,
  and extracted skylight 15 outdoors, zero enclosed, 15 reopened. Six
  screenshots inspected. Exact wiggle animation and train-mail particles
  remain open.
- **[review]** Hold a Postbox and select a registered Train Station, then place the box
  within five blocks. Repeat for a second station. Give each an address and
  dock a train with a mounted chest. Check that only outbound packages load,
  matching packages unload at the destination, and restart preserves both
  targets and inventory. The bot scenario covers this loaded chest route;
  bot scenarios also cover mounted vaults and offline delivery with a
  persisted buffer restored when the destination reloads. Real-client target
  feedback, mailbox flag and particles and other mounted inventory types
  remain to be checked.
- **[auto]** Use a Train Schedule in the air to select retrieval, delivery or retrieval
  then delivery. For retrieval, also test a typed address filter. Install it
  on a docked train; verify that it selects a reachable station with matching
  outbound mail, then delivers only packages accepted by the destination.
  Restart between instructions and reclaim the original program. The interim
  menu is not the released full timetable/condition editor.
- **[auto]** Sneak-use a port with an empty hand to open the interim configuration screen.
  Use a clipboard on each addressed port without sneaking: expect a new
  unchecked hash-prefixed address, no inventory opening, no duplicates or
  blank entries, and persistence after restart. The server scenario passes;
  the action-bar feedback remains to be checked on a real client.
  Enter an address, save, reopen, clear it, and switch send/receive mode. Use
  a Package Filter in the air and repeat the address edit; move the original
  filter away before confirming to test rejection of a stale edit. This is a
  separate configuration screen, not the released integrated inventory GUI;
  wildcard entry, connected-target display and animation remain pending.
- **[review]** With iron chains in hand, click two Chain Conveyors six blocks apart.
  Expect two chains consumed and the remote conveyor to turn at the source
  RPM. Select a conveyor with a Frogport item, then place the port nearby.
  Address a package to the receiving port and check delivery into the chest
  below it. The ten-tick catch holds the package outside the inventory and
  survives restart (bot-verified while frozen at nine ticks remaining).
  The outbound deposit is held in the Frogport until its sixth tick; breaking
  its destination mid-deposit drops one exact package (both bot-verified).
  Check the actual hinged head, tongue extension, package and rigging motion,
  approach anticipation, catch/deposit sounds and particle effects against
  Create 6.0.10. The server-side display identities, delivery, restart
  reconstruction and break cleanup are scenario-verified; the graphical
  [transport fixture](../tests/client/create-logistics-frogport-transport.txt)
  passed 131/131 on the interpolated-head candidate: real placement and linking,
  deposit/catch sounds, catch particles, active display identities, two restarts,
  exact delivery and retained source contents. The four inspected screenshots
  show head opening and tongue extension during transport, but the tongue
  appears to extend away from the target conveyor and the package is not
  clearly visible in the captures. Frame-accurate visual parity remains open.
  Apply Engineer's Goggles to a Frogport, observe
  the decorated head and gold equip sound without consuming the goggles,
  then equip the item and restart. The server-side scenario verifies the
  decoration, retained item, head-slot equip and display cleanup. The strict
  [real-client fixture](../tests/client/create-logistics-frogport-goggles.txt)
  passed 73/73 against the integrated overflow-body fix: base, body and head
  variants receive skylight 15 before and after restart and are removed on
  break. Five screenshots confirm the textured base and decorated head;
  a follow-up on the interpolated-head candidate passed 74/74 with explicit
  disconnect and clean shutdown. The worn goggles geometry remains visibly
  offset. Open the
  Frogport inventory with two players, close each menu in turn, then restart.
  Expect a 60-degree head opening and quarter-block tongue while either menu
  remains open, and the open/close sounds. Two-viewer, restart and replacement
  display assertions pass. The [real-client manual fixture](../tests/client/create-logistics-frogport-manual.txt)
  passed 59/59: intermediate head rotation, quarter-block tongue, one open and
  one close sound, skylight 15 and closed state after restart. The two-player
  graphical case, worn goggles model, release inventory screen and hover
  overlay remain client checks.
  Verify wheel model, orientation and selection feedback. Compare looping
  and travelling package bodies, rigging, rotation and sway with the release;
  ensure stopping/restart restores them and delivery removes the displays.
  The server-side package projection and cleanup are scenario-verified.
  The [real-client motion fixture](../tests/client/create-logistics-chain-package-motion.txt)
  passes 101/101: both body and rigging have distinct intermediate rotations
  on 19/27 forward and 26/27 reversed ticks, retain their skylight and exact
  payload, and reconstruct after restart. Four captures inspected. Exact
  release frame curves, wheel/shaft geometry and scrolling UVs remain open.
  Compare both rendered chain strands and endpoint guards, including a sloped
  connection, motor reversal and removal. The server-side span/guard geometry,
  restart reconstruction and cleanup are scenario-verified. The guard uses a
  cuboid approximation of the released OBJ. The horizontal
  [real-client fixture](../tests/client/create-logistics-chain-spans.txt)
  passes 97/97: both guards sample skylight 15 before/after restart, both
  strands reverse, and disconnection clears the spans and guards. Four
  screenshots inspected; wheel/shaft OBJ geometry and exact guard shape
  remain open (#926), as do scrolling UVs and sloped client checks.
  Ride a straight strand with a wrench,
  stop and reverse the motor, sneak to dismount, then remount after restart
  and replace the wrench; the server-side bot scenario passes these checks.
  Direct endpoint wrench mounting, stopped-loop package placement, exposed-loop
  Frogport selection and delivery also pass before/after restart. The actual
  [riding fixture](../tests/client/create-logistics-chain-riding.txt) passes
  105/105: stationary suspension across the flying-kick window, motion and
  reversal, mount/dismount sounds, restart and loss of the rideable item.
  The [third-party fixture](../tests/client/create-logistics-chain-rideable.txt)
  passes 95/95: Refined Storage wrench in either hand, offhand disconnection,
  exact chain refund and restart. Four inspected captures show the held tools,
  chain and interaction feedback; release skyhook rendering/pose and branch
  selection remain pending.
  Direct right-click retrieval of looping and travelling packages, obstruction
  rejection, exact contents, full-inventory overflow and restart are covered
  by the passing `tests/scenarios/create-logistics-chain-pickup.txt` fixture.
  `tests/client/create-logistics-chain-pickup.txt` covers the actual input,
  inventory and before/after/restart screenshots. With persisted player data
  enabled, the real-client fixture passed 60/60 on engine `a7689bc090d8`:
  exact package identity, tooltip, address and payload survived retrieval and
  restart. The four inspected screenshots show the textured suspended box,
  held item and empty conveyor after pickup and restart. Full conveyor visual
  parity remains separate.
  Select both connected endpoints with the Frogport item and place it under
  the straight segment. Send an addressed package from each direction after
  reversing the motor; confirm the target and delivered items survive restart.
  Direct selection of the rendered mid-span chain is server-side scenario
  verified; check selection feedback and the displayed point in the real client.
  Put a chest under the sending Frogport with an ordinary item, a package
  addressed to that port and a package for the remote port. Only the remote
  package should leave, and only while the conveyor runs. Replace the chest
  with a Packager and check its finished output is collected; compare the
  tongue and package animation with the release (graphical check pending).
  Sneak-use a wrench on the strand to disconnect it; check the survival chain
  refund, intact travelling package drops, and that a repeated attempt cannot
  refund the same link. The direct removal, two-chain refund, intact package
  drop and repeated attempt are scenario-verified.
  Connect an eight-block span with one chain in the selected slot, one in the
  main inventory and three in the offhand; exactly three are consumed, preserving
  the remaining offhand components. Duplicate and insufficient-cost attempts
  leave inventory and adjacent blocks unchanged. Fresh/restart bot checks pass.
  Sneak-wrench the middle conveyor of two spans (eight and six blocks); the
  five chains and one conveyor return directly, both peers disconnect, and
  creative pickup adds nothing. Fresh/restart bot checks pass.
  The [real-client linked Frogport transport fixture](../tests/client/create-logistics-frogport-transport.txt)
  passed 160/160 on the 26.3 client. It verifies both ports with ordinary
  survival input, deposit and catch sounds, catch particles, lit package
  models, deposit rigging, and restart during both animations. Head rotations
  interpolate and the tongues extend toward the chain from their hinges.
  The inspected chain-side captures show the package at both ports. After
  restart the chest contains one 17-diamond package and the display clears.
  Hover nameplate and two-player inventory presentation remain open.
- **[review]** Attach Stock Links to Packagers from each mounting face, tune a second link
  and a Stock Ticker by right-clicking an existing link, and place the tuned
  blocks. Check facing, waterlogging, network retention and clearing a tuned
  item in the air. Add a keeper beside the ticker, check the stock totals and
  request multiple listed items; verify quantity edits, pagination and delivery
  address entry. Save a Redstone Requester cart, toggle partial requests, restart,
  and pulse it. The fallback dialog is functional but not the released stock GUI.
  Connect a comparator and dust to the requester: expect strength zero on strict
  shortage, 15 on success and after restart (including a newly placed comparator),
  then zero when the requester's input power is removed. The extended
  [stock scenario](../tests/scenarios/create-logistics-stock.txt) verifies these
  outputs and exact package quantities. Dedicated real-client fixture
  [requester comparator](../tests/client/create-logistics-requester-comparator.txt)
  covers the same transitions and passes 76/76 on candidate `18ae139738`.
  Four inspected screenshots show the comparator, dust and lamp off during
  shortage, lit on success and after restart, and off after removing input.
  The two retained packages are visible after success and restart.
- **[review]** Connect comparators to a Packager, Re-Packager, Frogport and dyed
  Postbox. Expect strength 15 while the machines animate or hold a box, zero
  when empty and idle. The 18-slot ports should give 0, 1, 8 and 15 for empty,
  one, half and completely filled inventories respectively. Verify pickup,
  inward animation, hopper/chute extraction and restart. Expanded bot fixtures
  passed fresh and after restart on cached server `357c113fa37b`. The initial
  [real-client lamp scenario](../tests/client/create-logistics-comparators.txt)
  passed 59/59, with all four screenshots inspected: both lamps off, on,
  still on after restart, and off after extraction. The screenshots also
  show missing Packager moving parts and inconsistent Frogport lighting;
  these are not accepted as release visual parity. Extended model-presence
  checks and a deterministic restart lighting setup await a free client slot.
- **[review]** Verify a populated adjacent Blaze Burner opens the ticker cart, while an
  empty cage does not count as a keeper. Click the populated burner holding a
  shopping list; verify exact payment and stock dispatch. Clicking the burner
  without a shopping list must leave the cash register untouched; collect
  payments at the ticker. These pass the fresh/restart stock editor and shop
  scenarios. [Seated-keeper real-client fixture](../tests/client/create-logistics-seated-keeper.txt)
  passes 109/109: natural seating, unique adjacent ticker, ambiguous ticker
  fallback to vanilla trading, exact payment and package, restart, raised
  ticker and ordinary trading after removing the seat. Four screenshots
  inspected, including merchant UI and checkout feedback. Released ticker
  GUI and keeper visuals remain open.
- **[review]** Place a populated Blaze Burner next to a ticker, then add a second ticker.
  Expect exactly one released logistics hat, facing with the burner, while an
  empty cage has none. Remove one ticker, then the last, and restart with a
  keeper present. Server display counts and restart reconstruction pass
  [the scenario](../tests/scenarios/create-logistics-keeper-hat.txt).
  [Real-client scenario](../tests/client/create-logistics-keeper-hat.txt)
  passes 50/50 after correcting the floating-hat offset. Four inspected
  captures show centered hats, opposite facings, restart and removal, with
  extracted skylight 15 and no renderer errors. Released head bob,
  heat-render override, dynamic tracking and fullbright lighting remain open.
- **[review]** Install two held filters in the ticker categories dialog, verify first-match
  order, hide a category for one player but not another, reorder, replace and
  remove filters, and break the ticker. Exact item refunds, stale actions and
  persistence pass the bot scenario. Verify the actual category GUI and typed
  rename with the client; full inventory currently prevents removal/replacement.
- **[review]** Connect two stock sources at the same coordinates in separate loaded dimensions.
  Disable the remote link and verify a strict shortage leaves both inventories
  unchanged; enable it and request 25 diamonds (12 local, 13 remote). Both
  fragments and the five remaining remote diamonds persist across restart.
  Bot scenario passes; verify the remote network display in the client.
- **[auto]** As the owner of a placed Stock Link, lock its network while another player
  has a cart open. The stale cart and new keeper interactions must be rejected,
  while redstone automation still dispatches. Restart, unlock as the owner,
  and verify another player can request stock but cannot toggle the lock.
  Bot scenario passes.
- **[review]** Tune Factory Gauge items, place them against floor/wall/ceiling and configure
  separate ingredient/output networks. Check all four panel hit targets, filter
  and stock/promise indicators, addressed ingredient packages and restart. The
  backend multi-network shortage/debit/promise scenario passes. The
  [stock baseline client scenario](../tests/client/create-logistics-stock-baselines.txt)
  passes 82/82, covering restart, observer loss, retained promise and later
  observed arrival. The resolved lit diamond filter and three inspected
  captures show the visible package and colored paths.
  Storage satisfaction plays the two confirmation sound packets, without replay
  at zero demand, steady satisfaction or restart. The real-client fixture
  observes exactly one of each event before and after restart, then exactly
  two of each after replenishment (64/64 steps passed). Subjective pitch and
  volume comparison remains separate.
  [Server scenario](../tests/scenarios/create-logistics-factory-confirmation.txt);
  [client fixture](../tests/client/create-logistics-factory-confirmation.txt).
  Bot-driven editor promise expiry (never, 30 seconds, 1–30 minutes) and exact-filter
  network/local promise clearing pass across restart. Verify the controls and
  status feedback visually, including a restocker with a pending delivery.
  Activate and deactivate a live crafting recipe from the connected gauges.
  The [server scenario](../tests/scenarios/create-logistics-factory-crafting.txt)
  verifies exact quantities, sparse 3x3 placement, stale ingredient rejection,
  package order context and restart. The
  [client scenario](../tests/client/create-logistics-factory-crafting.txt)
  passed 66/66 on the rebased Create archive. All four captures inspected:
  activation, active two-plank text grid/output four, same layout after restart,
  and deactivation retaining the quantities. The actual released item-grid
  controls and dark world models behind the dialog remain open.
  Reset a configured panel and disconnect all support links; the bot scenario
  verifies loaded reciprocal cleanup, retained network/other slots and restart.
  Check actual client feedback and panel redraw.
  Choose Relocate gauge, click an occupied destination slot (expect rejection),
  then relocate into an empty slot on the same gauge and on another matching
  gauge. Verify the copper break sound, exact filter, settings and rewired
  ingredient/support paths; the last moved panel leaves no old gauge block.
  Bot checks pass across restart. The target outline, bare-support placement
  (#622) and actual client redraw remain pending.
  Survival floor placement, reciprocal links, restart, wrench removal and actual package
  restocking pass. Normal survival block breaking also passes: two installed
  panels drop two gauges and the loaded peer loses its connection, including
  after restart. Plain wrench clicks cycle the four arrow path modes (bot-tested
  across restart); automatic obstacle avoidance, locked bends, ingredient arrows,
  redstone arrows and dotted Display Link paths are also bot-tested across restart.
  Generated pack contains their tinted definitions, models and release textures.
  Verify actual arrow geometry, tint appearance and feedback in the client;
  a request with one sufficient and one insufficient ingredient now projects
  white/red pulses on their respective paths, then decays to the base tint.
  The bot verifies both peak colors, no partial debit, decay and restart
  reconstruction in [the pulse scenario](../tests/scenarios/create-logistics-factory-pulse.txt).
  Ingredient paths also use the release's animated UV texture during active
  requests; support links and dotted Display Link paths stay static. The
  fixed-capture real-client case is
  [create-logistics-factory-pulse.txt](../tests/client/create-logistics-factory-pulse.txt)
  and now asserts reciprocal links and the exact peak colors before capture.
  All eight animated directional models and the animated PNG are present in
  the generated pack, including the released two-tick animation metadata (#1383).
  The corrected panel/connection projection cancels the client's extra Y(180)
  and uses exterior lighting for transient filter and path stacks. The real-client
  fixture passed 55/55 on both integrated and isolated landing candidates: six panel/filter
  models extract skylight 15, and inspected captures show centered filters,
  aligned paths, blue idle, white/red peak feedback and blue decay.
  Additive bulb glow, dynamic shapes and exact UV cadence remain open.
  Connect two panels to a Display Link on the same surface. Check ordered status
  rows, absence of gauge inhibition when the Display Link receives redstone,
  and removal of connections on either endpoint's destruction. The ordered
  connection state, passive redstone, restart and cleanup pass the bot scenario;
  the actual status display is tracked under #71.
  Check independent quarter-panel bodies, active/passive and restocker models,
  exact displayed filter items, red/white bulbs and removal cleanup. The bot
  scenario observes the expected display entities on floor and east/west wall
  mounts and after restart; actual client appearance, additive bulb glow,
  ceiling placement and dynamic shapes remain pending. Connect a satisfied gauge to a
  transmitting Redstone Link and a receiving link to another gauge; expect the
  receiver to pause that gauge. Remove stock, restart and break the link; the
  floor-mounted bot scenario verifies the signals, persistence and cleanup.
  Check the corresponding indicators and wall/ceiling interactions on the client.
- **[review]** Place a table cloth and add four different display items; remove them in reverse
  order. Program another cloth at a stocked ticker, place it near the ticker,
  and click the price tag with a currency item as its owner. Sneak-use the tag empty-handed to edit
  the price, change the quantity, swap currency and check the quantity persists.
  A second player must not be able to change the price. Check the shopping
  list with an empty hand and restart. The managed dialog is an interim
  interaction. The top/side price-tag models and currency item now project
  from the released poses. Verify all four facings, adjacent cloth and solid
  support occlusion, currency orientation and size, and removal. The bot
  scenario verifies top/side switching, targeted currency replacement,
  rejection of off-tag currency clicks and restart cleanup; the value board
  still needs client checks. The [price-tag client scenario](../tests/client/create-logistics-price-tag.txt)
  passed 60 steps including off-tag rejection, owner currency replacement,
  unchanged held stack, and restart reconstruction of the side model and
  diamond display. Inspected screenshots show the red cloth, diamond and gold
  price item; the oversized carrier selection outline is still visible.
  The [hotbar basket client fixture](../tests/client/create-logistics-shop-hotbar.txt)
  passes 67/67 with player-data saving enabled on candidate `18ae139738`.
  Ordinary client input creates and reuses a single list across hotbar slots,
  increments its purchase count to three, retains both emeralds and all eight
  source diamonds, and preserves the list across restart. Two inspected
  screenshots show the held list, hotbar and added-to-list action bar.
  Use the shopping list on its stock ticker:
  insufficient payment must leave the list and goods intact; successful
  checkout must consume only exact matching currency, issue the addressed
  package, and consume the list. Restart, then collect the payment from the
  ticker. The [real-client checkout fixture](../tests/client/create-logistics-shop-checkout.txt)
  passes 88/88 on candidate `18ae139738`, with ordinary ticker and Blaze Burner
  interactions, failed payment and stale stock, exact split-stack payment,
  single addressed dispatch and restart-safe payment collection. All four
  inspected screenshots show the appropriate action-bar feedback, with the
  package visible on success and after restart. The released full GUI remains open.
- **[review]** Feed a ticker's payment register through a hopper and a chute; restart,
  extract both inventories and confirm exact quantities. Feed a Packager
  through a chute and verify unpacking. A Postbox must retain outbound
  packages and release them only after its address matches. The bot scenario
  verifies these paths. A second bot scenario verifies direct belt-end and
  normal-funnel register insertion and Postbox-to-Depot extraction before and
  after restart; repeat with a real client, including placement of the pushing
  belt funnel and visual feedback.

## Mounted Mechanical Saw (`db90e12`)

- **[review]** Mount a Saw sideways on a sticky piston with a chest and point it at an oak tree. Power the piston. Expect the Saw blade and contraption to move together, the Saw to pause as it cuts, and the tree drops to go into the chest.
- **[review]** Restart while the Saw is cutting. Expect it to resume and reach the same end position. Put a log in its path and reverse the piston. Expect the log to remain intact when the Saw faces away from it.

## Create palettes (`844a260`)

- **[review]** Craft or stonecut asurine, crimsite, limestone, ochrum, scoria, and veridium variants. Expect the recipe outputs and placed textures to agree. Break the blocks with the appropriate tool and check that the matching items drop.
- **[review]** Place pillar blocks against the floor, wall, and ceiling. Expect their grain to follow the placement axis. Build a wall with wood-framed windows and check the glass, frames, and item icons.

## Opaque palette carriers (`82ed195`)

- **[review]** Build a floor and walls from opaque Create stone with glass beside them. Expect the stone to appear opaque, cast shadows, and move with the chunk when you reconnect. Check for visible vanilla leaf models or particles while looking at and breaking the blocks.
- **[review]** Walk and sprint past a large palette build, then leave and re-enter its chunk range. Expect distant blocks to appear as their chunks arrive. Check for obvious stalls while they load.

## Mechanical Plough (`9810569`)

- **[review]** Attach a Plough to each side of a solid block. Expect it to face outward and have its scoop against the ground. Try the same placement against the side of a leaf block. Expect the item to stay in your hand.
- **[auto]** Mount an east-facing Plough on a sticky piston with a chest. Extend the piston over dirt, layered snow, and wheat on farmland. Expect tilled dirt, snowballs in the chest, and the wheat intact. Put an armor stand in the active path and expect the Plough to push it forward.
- **[auto]** Restart during the extension. Expect motion and snow collection to resume and the Plough to settle at the far end. Clear the retraction path, put fresh dirt below it, and reverse the piston. Expect it to return without tilling the dirt.


## Steam Engine and Powered Shaft (`7abe38e`)

- **[review]** Build a four-block Fluid Tank boiler with magma below it. Attach a Steam Engine to the side and use a Shaft on it while looking across the engine's axis. Expect the Shaft to appear two blocks outward on the perpendicular axis and the tank windows to close.
- **[review]** Pump water into the boiler. Expect the exposed shaft and its connected machines to turn. Replace the magma with a fueled Blaze Burner. Expect the moving shaft to speed up with the crank, linkage, and piston moving together. Inspect the stroke on side, floor, and ceiling installations.
- **[review]** Restart with the pump running. Expect rotation to resume. Use a Wrench on the engine to reverse it, then stop the pump. Expect motion to stop after the boiler's recent water supply runs out.
- **[review]** Remove the engine. Expect its piston, linkage, and connector to disappear and the shaft to remain. Repeat with a waterlogged shaft and check that the water remains in place.


## Boiler gauges (e20f71c)

- **[review]** Form a boiler with four tank blocks, passive heat, and a Steam Engine. Expect a gauge to sit against each exposed side of the bottom tank layer. Pump water into the boiler and watch the needle rise. Add active heat and expect a higher reading.
- **[review]** Cover one gauge with a solid block. Expect the other three to stay visible. Restart and remove the obstructing block. Expect the fourth gauge to appear again. Remove the last engine and expect all of the gauges to disappear.

## Steam Whistle (`8905d60`)

- **[review]** Craft two Steam Whistles. Place one on top of a Fluid Tank and the other on a side of a separate tank. Expect both to point away from their supports and show the correct floor and wall bases. Power both with redstone while the tanks are cold. Expect silence.
- **[review]** Put magma under both tanks. Expect the mouths to rise and vibrate while the whistles sound. Use a held Steam Whistle repeatedly on one pipe, then use a Wrench to cycle its octave. Expect half-block extensions, a lower pitch as the pipe grows, and each octave's own tone. Check the sound through several sample repeats.
- **[review]** Cut power to just one whistle. Expect its mouth to settle and its tone to stop independently of the second. Switch it back on, reconnect, and expect both tones to resume with their saved pitches. Move away and back while they remain powered to check how playback resumes at tracking distance.
- **[review]** Take away one supporting tank. Expect the whistle and its extensions to come down, its displays to disappear, and its sound to stop. Check both support orientations.

## Stone palette slabs (`64f999b`, `0e079bb`)

- **[review]** Craft and stonecut Cut Andesite Slabs and Cut Calcite Slabs. Expect each to use its own texture. Place one against the lower half of a face and the other against the upper half. Expect each to occupy the half you clicked. Walk onto the lower slab and under the upper slab to check collision.
- **[auto]** Place the same slab on its exposed half. Expect a full double slab and two slabs when mined with a pickaxe. Use two slabs in the recycling recipe and expect one matching full block.
- **[auto]** Pour water into a single slab, and place another slab into a water source. Expect both to hold water through restart. Merge a waterlogged single slab and expect the double slab to lose the water. Use a bucket on a dry double slab and expect water to pour beside it.
- **[review]** Build a large mixed floor of Cut Andesite and Cut Calcite slabs. Look from both above and below, pan past the floor, then leave and re-enter its chunks. Expect the correct half-block models to stay aligned with collision. Capture frame timing and any pop-in from the display-backed Calcite slabs.
- **[review]** Place Cut Calcite and Cut Dripstone slabs, walk over them, and mine them with the same pickaxe. Expect each to sound like its source stone and to drop one slab. Compare placement, footsteps, and breaking with the corresponding vanilla source blocks. Record any sound that follows the carrier block.

## Stone palette stairs (Pumpkin `f040199c4`)

- **[review]** Craft Cut Andesite Stairs at a crafting table and stonecut Cut Calcite Stairs. Expect four Cut Andesite Stairs per crafting recipe and one Cut Calcite Stair per stonecutting input. Place both upright and upside down in each horizontal direction. Expect the treads to align with collision and the texture to stay upright on the exposed faces.
- **[review]** Join each stair with vanilla Stone Stairs in both directions. Expect inner and outer corners to appear on either material. Remove the neighboring stair and expect the remaining one to straighten. Repeat upside down. Check the corner seams and walk over each joint.
- **[auto]** Place one of each material in water and mine another with a pickaxe. Expect a water source inside the placed stair and one matching stair from the mined block. Restart and expect the water, facing, and neighboring corners to remain.
- **[review]** Build equal large stair arrays from Cut Andesite and Cut Calcite. Pan across them and leave and re-enter their chunks. Expect all models to stay aligned, with the same result after reload. Capture frame timing and any display pop-in or carrier-dependent sounds.

## Moving stone slabs and stairs (`b46d430` and `5916765`)

- **[review]** Glue a Cut Calcite Slab and an upside-down Cut Calcite Stair to a Mechanical Bearing assembly. Power it and expect both blocks to keep their textures and face orientation as they rotate, with no stationary copies left at the source. Restart while the bearing is moving, then stop it. Expect the blocks to remain visible and come to rest as ordinary slabs and stairs.
- **[auto]** Move a waterlogged stair away from its source. Expect water where the stair started and a dry stair when you disassemble onto dry ground. Repeat over a water source and expect the placed stair to waterlog again.
- **[auto]** Assemble a stair that forms an outer corner with a fixed vanilla stair. Remove the fixed stair while the bearing runs, then stop the bearing. Expect the moved stair to straighten. Repeat with a fixed stair that makes an inner corner at the landing position. Expect the corner to form on disassembly and persist after restart.

## Vanilla wall shapes (Pumpkin `101e2f325`)

- **[auto]** Place a Cobblestone Wall between two Stone blocks and add a bottom slab above the wall. Expect both arms to rise and the center post to stay down. Swap the bottom slab for a top slab and expect both arms to lower.
- **[auto]** Add a Glass Pane to a third side. Expect a new arm and a raised post. Remove the pane, then stack another wall with its post raised. Expect the lower post to rise with the upper one.

## Create stone palette walls (Pumpkin `101e2f325`)

- **[review]** Craft Cut Andesite Walls and stonecut Small Veridium Brick Walls. Place them alongside Cobblestone Walls, Glass Panes and properly aligned fence gates. Expect each wall to keep its own material, connect across block types and block jumping like a vanilla wall.
- **[review]** Cover a straight section with a bottom slab, then swap in a top slab. Expect tall arms with the bottom slab and low arms with the top slab. Use a water bucket on a wall and restart. Expect the same post and arms, water inside the wall, and matching geometry from either side.
- **[review]** Assemble a Cut Calcite Brick Wall on a Mechanical Bearing and restart while it runs. Expect the wall to keep its material and arms through motion and reload. Change a neighbor at the landing point and stop the bearing. Expect the arms to update against the new neighbor.
- **[review]** Build equal large arrays of Cobblestone Walls and Cut Calcite Walls. Pan across them and cross the chunk boundaries in both directions. Record frame timing, overlay pop-in, texture seams, and any exposed Cobblestone Wall surface, especially looking along a row from below or through water.


## Vanilla pane and bar connections (Pumpkin `3d233d7d8`)

- **[auto]** Connect a Glass Pane to Iron Bars and a Cobblestone Wall. Add and remove a block above the pane. Expect the horizontal connections to stay in place. Remove one horizontal neighbor and expect only that side to retract.
- **[auto]** Waterlog Waxed Copper Bars and connect them to a wall. Expect the water to remain when you add a block above or remove the wall. Restart and expect the same connections and water.

## Create window and glass panes ([issue #39](https://github.com/devmogged/moddedMC-rust/issues/39), Pumpkin `3d233d7d8`)

- **[auto]** Craft Oak Window Panes from six Oak Windows and stonecut Glass Panes into Framed Glass Panes. Expect 16 from the crafting recipe and one from the stonecutter. Mine with a Silk Touch tool to recover a pane.
- **[review]** Place Framed Glass, Oak Window and Birch Window Panes between vanilla Glass Panes, Iron Bars and walls. Expect the arms to connect on the correct sides, recheck the ends after removing a neighbor, and compare the edges between matching panes. Look through Birch Window Panes at close range to check translucency.
- **[review]** Place a pane into a water source and another next to Waxed Oxidized Copper Bars. Expect the pane to hold water and the stock bars to keep their copper appearance. Restart and expect the same geometry and water.
- **[review]** Rotate an Oak Window Pane on a Mechanical Bearing. Restart while it runs, remove one neighbor at the landing position, and stop the bearing. Expect the moving pane to keep its material and update its arms on landing.
- **[review]** Pan across large arrays of Framed Glass and Oak Window Panes, including across chunk boundaries. Record frame timing, overlay pop-in, edge seams, and any differences between the two rendering paths.

## Create metal bars ([issue #40](https://github.com/devmogged/moddedMC-rust/issues/40), engine `bb5eeda87`)

- **[review]** Stonecut Andesite Alloy, a Brass Ingot and a Copper Ingot. Expect four of the corresponding bar per input. Place each alongside stock Iron Bars, Glass Panes and a wall. Expect copper placement sounds, a cap on the loose end of a single connection, and the correct shape at corners and junctions.
- **[auto]** Place Brass Bars in source water. Restart, then sneak-use a wrench in Survival. Expect one Brass Bars item in your inventory, water in the old position, and the neighboring arms to retract. Repeat in Creative and expect no recovered item.
- **[review]** Rotate waterlogged Brass Bars on a Mechanical Bearing. Expect water to remain at the source during motion. Restart and stop the bearing beside a different neighbor. Expect the rendered bars to keep their material through motion and reconnect and waterlog at the landing site.

## Create copper shingles and tiles ([issue #41](https://github.com/devmogged/moddedMC-rust/issues/41), engine `fbf208e11`)

- **[auto]** Stonecut copper ingots into shingles or tiles. Expect two full blocks per ingot. Stonecut each block into stairs or slabs. Place two matching slabs together and mine the double slab with a stone pickaxe. Expect two slabs back.
- **[auto]** Place copper roofing near vanilla copper and wax one side. Expect the unwaxed roofing to age and the waxed roofing to keep its color. Use an axe twice on a waxed, waterlogged stair. Expect wax removal first, then one stage of scraping with the water and shape intact. Strike an exposed roof block with lightning and expect it to return to fresh copper.
- **[review]** Mount a waxed, waterlogged tile stair on a Mechanical Bearing. Run the bearing, restart the server, then stop the bearing. Expect the stair to show its roof material in motion and reassemble with the waxed finish, shape and water intact.
- **[review]** Build a roof with shingle blocks, slabs and corner stairs. Expect the released textures to load. Check and record seams on the upper faces. The stock-client pack currently uses fixed models for these faces.

## Create metal ladders ([issue #42](https://github.com/devmogged/moddedMC-rust/issues/42), engine `98618b955`)

Use the official 26.3 client with the Fabric companion and the server resource pack.

- **[review]** Stonecut Andesite Alloy or a Brass or Copper Ingot. Expect two matching ladders. Attach one to a wall. Look down and use another ladder on it. Expect it to hang beneath the first even where the wall stops. Look up and extend the supported run. Expect each assisted placement to spend one ladder in Survival.
- **[review]** Climb a run of each metal and press sneak while on it. Expect the same movement as on a stock ladder. Check the hit outline, orientation, hoop texture and whether touching ladders hide the right faces.
- **[auto]** Place a brass ladder into source water under another brass ladder. Restart and expect both ladders and the water to remain. Remove the upper ladder and expect the lower ladder to drop, leaving water behind.
- **[review]** Place a ladder where a second shoulder wall can support it. Use a wrench from above and expect the ladder to turn onto that wall. Sneak-use the wrench in Survival and expect the ladder item back. Place stock waxed copper trapdoors beside the run and check that they retain their original appearance and remain unclimbable on their own.

## Create metal scaffolding ([issue #56](https://github.com/devmogged/moddedMC-rust/issues/56))

Create 6.0.10. Use Java 26.3 with the updated Fabric companion and accept the server pack.

- **[review]** Stonecut Andesite Alloy, a Brass Ingot and a Copper Ingot. Expect two matching scaffolds from each. Place one against the side of a wall above air and extend it from the side. Expect a vertical stack that stays up when the wall is removed.
- **[auto]** Look along a matching row and use the top face. Expect the row to extend in the direction you face. Use a side while sneaking. Expect the row to extend toward that face, spending one block per placement. Fill seven positions in a row, click from the start, and expect the eighth position to remain empty.
- **[review]** Jump into a column and sneak on a non-bottom segment. Expect to climb and descend. Walk onto the top from an adjacent block and expect to stand on the platform. Step into a bottom segment from below and expect its upper half to block movement. Check the outline with the matching scaffold in hand, then with an empty hand.
- **[auto]** Extend a row into source water. Restart and expect it to remain waterlogged. Sneak-use a wrench in Survival and expect the scaffold item back and the water to remain.
- **[review]** Build a floating 3?3 platform of one metal and remove one corner. Expect connected top textures, the inner corner tile and hidden side seams. Place a second metal next to it and expect the colors to stay separate.
- **[review]** Place stock bamboo scaffolding and waxed copper trapdoors beside all three variants. Expect bamboo to collapse normally when unsupported and stock trapdoors to retain their original look and behavior.

## Create stationary trapdoors (`1b67ac3b`, [issue #58](https://github.com/devmogged/moddedMC-rust/issues/58))

Use Java 26.3 with the Fabric companion and the server resource pack.

- **[review]** Craft a Train Trapdoor and a Framed Glass Trapdoor. Place each on the upper and lower halves of a wall and on the top and bottom faces of a block. Expect each hinge, hit outline and opening direction to match the placement. Expect the Train Trapdoor to show its metal texture and the Framed Glass Trapdoor to let you see through it.
- **[auto]** Toggle each by hand, then power it and toggle it by hand again. Expect one movement and one iron trapdoor sound per toggle. Remove and restore power and expect the next redstone edge to set the corresponding open state. Throw a wind charge near an unpowered trapdoor and expect it to toggle. Repeat with a powered trapdoor and expect its state to stay put.
- **[review]** Put two matching trapdoors side by side in the same half. Expect the touching faces to be hidden. Open them together and check the side seam. Put one of each material next to the other and expect their borders to stay visible.
- **[auto]** Place a Framed Glass Trapdoor in source water, open it, and restart the server. Expect the opening and water to persist. Sneak-use a wrench in Survival and expect the item back with the source water left behind.
- **[review]** Place a stock Waxed Oxidized Copper Trapdoor nearby and open it. Expect vanilla copper textures and the original collision and sound.

## Framed Glass Trapdoor connected textures (`d9024929`, [issue #58](https://github.com/devmogged/moddedMC-rust/issues/58))

- **[review]** Place a 3 by 3 floor of Framed Glass Trapdoors in the same closed half and leave one corner empty. Expect the frames to join on both sides of the floor, with an inner corner around the missing tile. Put one trapdoor in the other half and expect a frame along that edge.
- **[review]** Build a wall of open trapdoors with the same facing. Expect matching edges to join vertically and horizontally. Waterlog or power one without changing its open state and expect the frame to stay joined. Add a Train Trapdoor at the edge and expect the glass frame to end there.
- **[review]** Open or close a block at a chunk boundary. Expect its neighbor to update the border as soon as the block moves. Rejoin and expect the same connections.

## Create trapdoors on contraptions (`f8cd2dc9` assembly, [issue #58](https://github.com/devmogged/moddedMC-rust/issues/58))

- **[review]** Open a waterlogged Framed Glass Trapdoor on an upward Mechanical Bearing and start it. Expect the open trapdoor to rotate while the water stays at its source. Rejoin after a restart and expect the same shape in motion. Stop the bearing and expect the trapdoor to return open and waterlogged.
- **[review]** Aim at the closed panel as it rotates and use it. Expect it to open in place with a wooden trapdoor sound and leave the new opening clear. Try clicking through a stone block and expect no toggle. Check again on a fast bearing and from a seat.
- **[review]** Hold Super Glue and click a closed Train Trapdoor as one corner of a glue selection. Complete the selection on the adjacent bogey. Expect the glue to attach and the trapdoor to stay closed. Assemble the train and confirm that the trapdoor travels with it.
- **[review]** Open a Train Trapdoor on an assembled train while it is docked, then restart and disassemble the train. Expect the opening to persist. Try the same click with the train in motion and check that the click follows the displayed panel.

## Saints Dragons 0.9.88

Use Java 26.3 with the matching Fabric companion, the Saints Dragons server mod and its server resource pack. Compare with the 0.9.88 Fabric reference where possible. These are pending manual checks; the headless bot cannot certify rendering, key handling or screen appearance.

- **[review]** Tame adult Cindervane, Raevyx, Ignivorus, Volitans, Nulljaw, Atroxiia, Stegonaut and Varasuchus. Saddle the three required species. Mount each, pan in first and third person, turn, move, jump, swim or fly as appropriate, and trigger a rider animation. Expect the rider to follow the released animated locator without sliding, clipping through the body, camera jitter or yaw flips. Check Nulljaw's hanging position. With two players on Cindervane, verify distinct owner/guest seats, owner priority and safe dismounts; repeat after reconnect and while watching from the other client. **[manual]** simultaneous first-person rider/observer visuals require a separately coordinated second graphical client; seat logic can use a bot.
- **[review]** Toggle Cindervane melee to slash grab and hit a valid target. Expect the target to follow the animated right grab bone through the hold, then release; check ordinary seat restoration when the grab fails, passenger leaves or dragon dismounts. Watch both rider and observer views through a turn.
- **[review]** Open a Draconic Crucible, insert fuel and a released recipe, shift-click inputs and start processing. Expect the released atlas, correct slot positions, charge and progress strips, start-button state, input locks and output. Open from two clients and verify shared refresh, then reopen after restart. Record any texture or layout mismatch.
- **[review]** Open Draconic Codex with adult, juvenile and bound entries. Expect the released book, species/age portraits with correct gender/variant textures and mouse rotation, stat icons, brushing animation, ecology item icons and scrolling. Open the ally panel, add/remove a typed online name, verify both lists and capacity, and confirm entry removal affects only that owner's record. Reopen after reconnect.
- **[review]** Trigger Ignivorus roar or Dragonlord sword R and Stegonaut ground slam. Expect the released magma/amethyst pillar models, textures, orientation and scale, emergence and subside clips, and no remaining displays after expiration. Watch from both clients.
- **[review]** Trigger Blood Tempest katana melee chain and Raevyx chain lightning. Expect red and blue-white layered arcs respectively, connected to their endpoints, with the released grow/flash/retract or flicker/fade timing. Repeat with moving targets and check cleanup and visibility from different angles.
- **[review]** Trigger Ignivorus fire breath, Volitans water and poison breath, and Raevyx beam. Expect textured ribbons in the aimed direction, the correct tint, width and layer ordering, and timely disappearance. Rotate the camera, move the dragon and compare camera-facing/scrolling behavior with the reference; record differences.
- **[review]** Fire Cindervane magma volley, Ignivorus charged fireball, Volitans poison orb and ultimate spines. Expect released geometry where staged, sensible orientation and tracking through impact, without duplicate vanilla carriers or lingering effects. Record remaining Arrow of Venom renderer differences.
- **[review]** Toggle Nulljaw cloak with H while mounted. Expect the dragon rig and rider to become invisible as in the reference, with the rider anchor retained; check from an observer, after toggling off, expiry, dismount, death and reconnect. Record any carrier visibility or stale effect.
- **[review]** In Controls, confirm eight dragon bindings: ascend, descend (Left Alt), accelerate, tertiary (G), primary (R), secondary (H), melee toggle (X), flex (Ctrl+4); ascend/accelerate are initially unbound. Rebind them and verify press, hold, release, vanilla attack/use and movement double taps (including on each applicable dragon). Check Dragonlord jump/flight boost and Blood Tempest directional dodge, and verify vanilla attack/use outside a mount is unaffected.
- **[review]** Recruit Ivy, place a Totem of Undying in her inventory and deliver a lethal hit that does not bypass invulnerability. Expect one totem consumed, Ivy saved with the released effects, sound and event animation visible to the nearby client. Repeat without another totem and expect downed behavior rather than a second rescue.
- **[review]** Locate Ivy's generated house. Inspect the framed Armaralis Egg, remove it and view its inventory tooltip. Expect the released player-head texture and yellow non-italic name, with the movement modifier preserved. Record frame visibility or styling differences after reconnect.

## Create Redstone Links ([issue #64](https://github.com/devmogged/moddedMC-rust/issues/64))

- **[auto]** The [Redstone Link display fixture](../tests/client/create-redstone-link-display.txt) passed all 76 steps on the 26.3 client. The floor and ceiling antennas face the release direction, and all four wall antennas point up with their plates against their supports. The inspected captures show the textured mounts and powered transmitter and receiver. The receiver's lamp stays lit through restart and turns off when the source is removed.
- **[review]** Compare the Redstone Link plate's collision and selection outline with the released shape on all six faces.
- **[review]** Click the upper and lower frequency slots with an item. Expect a small copy of the item drawn in that slot, facing out of the plate, an item-frame sound, and the held item kept. Click with an empty hand to clear a slot. Use dyed leather armor in two colors and expect them to count as different frequencies.
- **[auto]** Sneak-click a link with an empty hand and expect the mode to toggle. Hold a Linked Controller and expect a click on a slot not to set the frequency.
- **[auto]** The [Linked Controller fixture](../tests/client/create-linked-controller.txt) passed 40/40 on the 26.3 client. The Forward action powers the receiver while held, plays the press sound, and releases power when the key is released. The same input works through a mounted lectern after restart and reconnect.
- **[review]** Activate a Linked Controller in the offhand with an empty main hand and operate an empty-frequency receiver; a differently bound receiver must remain off. Switch away from the controller (with no offhand controller) or enter spectator mode and expect active input to release and remain off until explicitly reactivated. Server behavior is scenario-verified; check the client overlay, input capture and movement suppression separately. [Scenario](../tests/scenarios/create-linked-controller.txt)
- **[review]** Sneak-use the main-hand Linked Controller to open twelve ghost samples in two rows (Forward, Back, Left, Right, Jump, Sneak columns). With a stack of seven diamonds on the cursor, click both Forward samples, return the cursor stack, then clear the second sample with an empty cursor. Expect one ghost diamond and seven real diamonds, including after restart. Configure a matching receiver and verify Forward activates it. Replace the controller while the editor is open and confirm the new item's data is untouched. Stock-menu server scenario passes; exact released layout and owner-slot/shift/drag/clone policies remain pending (#632). [Scenario](../tests/scenarios/create-linked-controller-editor.txt)
- **[review]** Mount a Linked Controller on an empty vanilla lectern in survival. A lectern containing a book must remain unchanged. Sneak-use a second controller and verify that the two controllers exchange, including their settings. Use the mounted controller with an empty hand, press and release an assigned input, then walk out of reach: the matching receiver must release and stay off. Repeat after restart; sneak-use with an empty hand and recover the exact mounted controller from the front of the lectern. The bot verifies the book placement, private item-frame click and removal sound packets, and one retained controller drop. In a real client check the mount/swap/removal audio, distinct press/release pitch, private click audibility with a second player nearby, controller model and movement suppression. [Scenario](../tests/scenarios/create-lectern-controller.txt) [Issue #71](https://github.com/devmogged/moddedMC-rust/issues/71)
- **[review]** Break the block a link hangs on and expect the link to drop as an item. Rejoin after a restart and expect the frequency items, mode and output to look the same.
- **[review]** Assemble a side-facing transmitter on a mechanical bearing without glue. Expect both frequency icons to move with the plate, no receiver power while virtual, and no duplicate items or display icons. Restart while turning, stop at a quarter-turn, and expect the rotated link to retain both frequencies and respond only to destination power. Restart again. The server scenario verifies network transitions, stored frequency IDs and exact frequency display counts; real-client model orientation and interpolation remain to be checked. [Scenario](../tests/scenarios/create-bearing-mounted-redstone-link.txt)

## Create Analog Lever ([issue #71](https://github.com/devmogged/moddedMC-rust/issues/71))

- **[review]** Place an Analog Lever on a floor, wall and ceiling. Expect the released base orientation and a lever handle that reflects the output strength. Click fifteen times and expect strength 15; sneak-click to return to zero. The redstone output should update fifteen ticks after the last change, and the clicked lever should retain its value across restart.
- **[review]** Connect wire and a lamp through its supporting block. Expect the wire's analog level and the lamp's strong-power response to match Create. Remove the support and expect one lever item to drop. The dynamic handle and click particles need client verification; indicator tint and ambient particles remain missing. The equipped goggles text is covered by [the real-client goggles scenario](../tests/client/create-goggles.txt).

## Create Engineer's Goggles ([issue #563](https://github.com/devmogged/moddedMC-rust/issues/563))

- **[auto]** Equip and remove goggles, inspect a generator, basin, fluid tank, analog lever, boiler and an independent add-on block, change live values and sneaking state, and verify clearing on target removal, expiry and disconnect. [Real-client scenario](../tests/client/create-goggles.txt) passed 92/92, including reconnect and clean render diagnostics; inspected generator, basin, independent machine and unequipped captures. [Two-viewer server scenario](../tests/scenarios/create-goggles-privacy.txt) passed owner registration, isolated values and individual clearing. Add-ons own their individual providers through the shared ABI. Exact evidence is on [#563](https://github.com/devmogged/moddedMC-rust/issues/563).

## Create brass diodes ([issue #71](https://github.com/devmogged/moddedMC-rust/issues/71))

- **[review]** Place each pulse diode with its input facing a redstone source. Expect the Pulse Repeater to produce a short pulse after its delay, the Pulse Extender to hold output after input falls, and the Pulse Timer to pulse periodically until input inhibits it. Right-click to invert output. Check directional models and restart persistence. Empty-hand sneak-use on the top face opens interval units and values; set 4 seconds, 60 ticks, 60 minutes and the minimum 2 ticks. Verify inversion remains unchanged and the values persist after restart. This alternative dialog and clipboard timing capture are bot-verified; the release long-press scroll board is pending.

## Create storage and bells ([issue #71](https://github.com/devmogged/moddedMC-rust/issues/71))

- **[review]** Place three Item Vaults along the same axis. Expect their casing to join and end faces to match the release. Fill through a hopper at one end and extract through another at the opposite end. Break the middle member and expect the remaining inventories to stay with their physical members. Check the larger 2x2 and 3x3 vaults separately; the current host output slot limit is 256.
- **[review]** Wrench a side face of the middle member of a loaded three-member vault; expect no change. Wrench its top face to split the vault, restart and wrench the top again to rejoin. The server scenario verifies all three physical inventories and exact components; inspect casing transitions and rotation sound in the real client. [Scenario](../tests/scenarios/create-item-vault-wrench.txt)
- **[review]** Assemble a connected two-member vault on a mechanical bearing with distinct named stacks in each physical member. Restart while moving, rotate 90 degrees, disassemble and confirm the controller, exact stacks and axis. Repeat on a horizontal bearing and confirm singleton vaults and no drops. Move a harvester with a vault containing 63 wheat and verify the harvested item fills the stack. Fresh/restart server scenarios pass; verify moving models, connectivity textures and inventory behavior with a real client. [Bearing scenario](../tests/scenarios/create-bearing-mounted-vault.txt) [Harvester scenario](../tests/scenarios/create-harvester-mounted-vault.txt)
- **[review]** Put an Item Hatch on a chest, configure its filter using an iron ingot and use its opening with a matching stack. Expect the filter icon and opening animation to face the player, a partial deposit to leave the remainder in hand, and the filter to survive restart. With both hands empty, sneak-use the opening with matching items in the main inventory; only slots 9–35 should deposit, preserving hotbar items and rejected/partial stacks. The bot scenario verifies that route and restart persistence. Occupied-hand sneak dispatch needs host #347. [Scenario](../tests/scenarios/create-item-hatch-bulk.txt)
- **[review]** Configure an Item Hatch with an offhand iron ingot, then invoke its opening with an offhand gold ingot and a selected stack of component-bearing iron. The selected stack supplies the deposit, including partial capacity, and the offhand gold remains unchanged. Restart and deposit the remainder, then sneak-use the filter hitbox with empty hands and matching items in the main inventory; the existing filter must stay installed. Server assertions pass; verify the released hand dispatch and filter icon with the companion client. [Scenario](../tests/scenarios/create-item-hatch-offhand.txt)
- **[review]** Place a Creative Crate and click the center of its top with a damaged item. Expect the released crate geometry, the sample icon facing up and the held sample retained. Extract several copies with a chute and then a hopper into a chest, insert unrelated items through a hopper and restart. Expect the exact sample and unlimited supply to persist; clear it with an empty hand and verify that extraction stops. Server scenario passed. Mount the crate with a harvester, verify the sample icon follows the moving crate and harvested drops are voided; disassemble and restart, then extract exact damaged sample copies through a hopper. Server scenario passes; mounted extraction interfaces and real-client visuals remain pending. [Scenario](../tests/scenarios/create-mounted-creative-crate.txt)
- **[review]** Set the crate sample using offhand damaged shears while holding a stick, then sneak-use with empty hands. The original sample and both held items must be preserved. After restart, replace the sample with different damage and clear it using ordinary empty-hand use. Server assertions pass; verify the icon and interaction with the companion client. [Scenario](../tests/scenarios/create-creative-crate-offhand.txt)
- **[review]** Place a Placard on a floor, wall and ceiling. Insert one damaged item, then probe with an exact match and a different damage value. Expect only the exact match to pulse redstone without consuming the probe. Check displayed item orientation and removal on break; left-click retrieval is still missing.
- **[review]** Place a Desk Bell on each supported face, ring it by hand and expect a twenty-tick redstone pulse, sound and motion. Place a Peculiar Bell and a Haunted Bell on floor, wall and ceiling mounts; strike across the released axis, trigger with redstone, and check the swinging bell and sound. Strike the Haunted Bell twice in quick succession and expect its recharge to prevent the second ring. Place soul fire below a Peculiar Bell and check that it converts without changing its attachment. On a moving bearing, check all three bell sounds on start, reversal and disassembly, and the radius-three haunted pulse with its 65-tick recharge. On an elevator, check ordinary bells ring on arrival rather than departure, including a restart mid-trip. Verify bells remain silent on a train, and compare moving models, soul effects and animation in a graphical client.
- **[review]** Place a Haunted Bell directly and check its twenty-tick soul effect without ringing. Place a Peculiar Bell on a wall over soul fire and expect a Haunted Bell with the same mount and facing, then convert a ringing Peculiar Bell and verify it can ring immediately. Check particles and conversion sound on the actual client. [Scenario](../tests/scenarios/create-bell-placement.txt)
- **[review]** Hold a Haunted Bell in either hand over dark, spawnable terrain for ten ticks. Walk to new terrain and check radius-three soul pulses, no duplicate particles at occupied positions during the 100-tick post-expansion wait, and a fresh warmup after removing the bell for at least 250 ms. Spectators should not create new pulses. Restart while holding the bell; the held stack must remain intact and the transient warmup reset. The headless fixture exercises the runtime and stack ownership but cannot observe particle packets. [Scenario](../tests/scenarios/create-held-haunted-bell.txt)

## Create Toolboxes ([issue #71](https://github.com/devmogged/moddedMC-rust/issues/71))

- **[auto]** In the stock-client equip dialog select Deposit all matching items. Fill a filtered compartment to 256 items from the hotbar and main inventory, check exact-component overflow remains in the player inventory, unrelated items remain untouched, and bindings to that box are removed even when no items can move. Repeat after restart. Server assertions pass; the release radial menu's multi-box shortcut and real-client interaction still need verification. [Scenario](../tests/scenarios/create-toolbox-dispose-all.txt)

- **[auto]** Open a toolbox containing five marked iron ingots, then replace its backing inventory through a server command with nine differently marked ingots. Shift-click the stale slot: the view must close without transferring any iron. Restart and reopen; withdraw exactly the nine replacement ingots with their components intact. Server assertions pass; verify the visible screen dismissal in the real client. [Scenario](../tests/scenarios/create-toolbox-menu-preimage.txt)

- **[review]** Place all sixteen colors facing each horizontal direction, including waterlogged placement. Compare released body, lid, drawer, item model and collision. Open a toolbox, deposit five iron ingots into a compartment, restart and withdraw them; check that the filter remains. Feed and extract through hoppers, including while a menu is open. Dye a loaded toolbox red in survival: the dye count, facing, contents and compartment filters must survive recoloring and restart. The bot verifies these data paths and the basic menu and hopper restart paths. With an empty selected hotbar slot, sneak-use the toolbox and select a filtered compartment in the stock-client equip menu: the slot should replenish to half a stack, return surplus, pause beyond 10 blocks, resume after restart, and disconnect on incompatible replacement. [Scenario](../tests/scenarios/create-toolbox-restock.txt) Choose another hotbar slot with an incompatible stack; expect relocation into existing filtered compartments and then the non-hotbar inventory, and explicit disconnect to return the tracked stack to the toolbox. [Scenario](../tests/scenarios/create-toolbox-unequip.txt) Mine a loaded named toolbox with a nearby equipped player; the bound items return and exactly one portable toolbox retains the inventory, filters, UUID and name, including replacement after restart. [Scenario](../tests/scenarios/create-toolbox-portable.txt) Store two differently worn tools of the same type and two differently tagged belt connectors in shared compartments, retaining all stack components. Check tool wear while equipped and return, nested toolbox/shulker rejection, and restart. [Scenario](../tests/scenarios/create-toolbox-compat.txt) Clear an empty compartment using the equip dialog, then refill it with the former item: disconnected hotbar slots must not reclaim the new contents, including after restart. [Scenario](../tests/scenarios/create-toolbox-filter-reset.txt) Mount a named, filtered toolbox on a piston harvester and verify the harvested drops fill its compatible compartment. Rotate a waterlogged toolbox on a bearing, restart while mounted, disassemble and check facing, water left at the original position, exact items, filters, UUID and name. Both server scenarios pass; real-client moving appearance, mounted extraction interfaces, binding edge cases, immediate attack pickup, non-player loot payloads, radial keybind UI, open-menu behavior (host #362) and animations remain incomplete. [Harvester scenario](../tests/scenarios/create-mounted-toolbox.txt) [Bearing scenario](../tests/scenarios/create-bearing-mounted-toolbox.txt)

The [real-client Toolbox inventory scenario](../tests/client/create/toolbox-inventory.txt)
passed all 52 steps with `save-player-data=true` (the durable transaction prerequisite
in #1517). Five iron ingots entered compartment zero, the player hotbar and cursor
were empty, and the server entity count was five. Withdrawal restored precisely five
ingots to the hotbar and emptied the compartment and cursor; server inventory and
screen dismissal assertions passed. The reviewed screenshot showed the five ingots
in the stock menu. The fresh Create package resolved the earlier missing factory
connection models (#1383), and the unchanged global render-error assertion passed.
Restart/filter persistence, released toolbox appearance and other interactions are
not covered by this scenario.
The release equip radial and filtered-slot selection remain outside this slice;
the current port still uses the documented server-menu fallback in
`mods/create/src/toolbox.rs`.

## Create Nixie Tubes ([issue #71](https://github.com/devmogged/moddedMC-rust/issues/71))

- **[review]** With a stick in the main hand, use a named tag, red dye and a two-page clipboard from the offhand on a mixed-color Nixie row. Expect both tubes to show the first entry of the selected page, retain their row indices and color across restart, and consume none of the held items. [Scenario](../tests/scenarios/create-nixie-offhand.txt)

**[review]** Clipboard checklist (pending real-client execution): copy an inverted diode with a held clipboard, sneak-place it, restart, sneak-pick it up, replace it, and remove the support. Confirm written model, orientation, retained settings and exactly one returned item. Copy entries from a placed written clipboard and both frequencies of a Redstone Link; confirm text/checkmarks, duplicate handling, and written model. Bot scenarios verify persistence, support removal, page merging and exact frequency components; diode inversion and timing Row/Value capture are bot-verified; held and placed companion editor: add First, create next page, add Second, edit to Updated, check it, place clipboard, erase checked page, add Placed and restart. Verify both entries, page and written model. Bot scenario passed. Release multiline/Unicode editor and exact visuals, attack/paste (#332) and item model overrides remain incomplete.

- **[review]** Place two Nixie Tubes in a row and power one. Use a named tag to write text across both, recolor with dye, and restart. Clear one with an empty hand and vary its redstone input. Expect release body models and mounting geometry; the stock glyph renderer and dynamic text are still missing and require client-side verification when available.
- **[review]** Select a Nixie row with a Display Link item, place the link on a vanilla Target block, open its source menu and select Redstone Power. Change the target's power, then power the link from a different face to hold the displayed value; remove that signal to resume. Restart and repeat. The server scenario verifies both row members and saved configuration; check link geometry, bulb animation and glyph rendering with a real client. [Scenario](../tests/scenarios/create-display-link.txt)
- **[review]** Bind a Display Link to an oak sign, choose Redstone Power - Line 2, and change the source signal. Check both sides, unchanged other lines and styling, and persistence after restart. The fresh/restart server scenario passes; multiline reservations and concurrent editing remain unverified. Repeat with a hanging sign and two named Depot stacks (40 A characters and 40 B characters): the server verifies 40 A + 20 B on both sides across restart, then 40 A when the second stack is removed. Check the actual visible text and clipping. [Hanging sign scenario](../tests/scenarios/create-display-hanging-sign.txt) [Scenario](../tests/scenarios/create-display-sign.txt)
- **[review]** Place two consecutive Depots behind a Display Link, bind a Nixie Tube and select Combine Item Names. Put differently named stacks on the Depots, restart, remove the second and replace it with an ordinary diamond. Check the names in order and the localized default name. The server scenario checks the stored components; glyphs, localization on signs and weighted ejectors remain open. [Scenario](../tests/scenarios/create-display-depot.txt) Stop a mechanical belt, put named stacks on separated centered segments and an adjacent depot, then bind a Display Link at the start. Verify names in scan order after restart and removal of the departed names when the belt resumes. [Scenario](../tests/scenarios/create-display-belt.txt)
- **[review]** Bind a Display Link to two adjacent Nixie Tubes, place it against a seat without mounting, and choose Entity Name. Sit and dismount; then seat a named mob, add the label Pilot, restart, rename the mob and remove it. Expect the actual passenger's name, no nearby mob names, and blank output when the seat is empty. Fresh/restart server checks pass; verify visible glyphs and localized default mob names in a real client. [Scenario](../tests/scenarios/create-display-seat-name.txt)
- **[review]** Configure Redstone Power on a two-tube Nixie row, reopen the menu and choose Edit Label. Type P in the companion editor, save, change to Progress Bar, vary the power, restart, and clear the label. The server scenario checks the persisted label and mode, both row members and width scaling; verify the actual editor texture, input focus, visible glyphs and clear button with the released asset jar in a real client. [Scenario](../tests/scenarios/create-display-labels.txt)
- **[review]** Place a Display Link on a Threshold Switch measuring a five-slot hopper and bind it to two adjacent Nixie Tubes. Choose Fill Level - Percent, fill half the capacity, then choose Fill Level - Progress Bar. Verify the half-filled four-character bar, restart, fill the remaining slots and check the full bar. The server scenario passes; actual glyphs, sign/board width and label editing remain unverified. [Scenario](../tests/scenarios/create-display-fill.txt)
- **[review]** Measure a three-member Item Vault, split it, then replace the observed storage with a Toolbox and Creative Crate. Check that the Threshold Switch reports the real filtered amounts and capacity, including the crate's 50% reading with a full-stack sample, and that both Nixie Tubes update across restart and clearing. A 480-slot vault must report 30720 item capacity rather than the automation cap. Server assertions pass; inspect the actual display and filter interactions in a real client. [Scenario](../tests/scenarios/create-display-owned-fill.txt)
- **[review]** For an add-on implementing the threshold observable service, check custom units in the Threshold Switch readout, signed minimum and maximum, adjustable thresholds and the percentage/progress-bar output across restart. The accumulator provider now passes a fresh/restart bot scenario: a switch facing a non-controller cell displays 25%, powers at 100%, stays powered at 75% after restart and clears at 64%; the linked Nixie and wrench text match. Verify real-client display rendering and controls. [Scenario](../tests/scenarios/ws4-createaddition-accumulator-threshold.txt)
  [Real-client scenario](../tests/client/createaddition-accumulator-threshold.txt) passed 113/113 steps on retained #2044 artifacts: actual survival link binding, percent selection, wrench adjustment to 65%, hysteresis and persisted Nixie text. The inspected wrench HUD shows exact percent units; both Nixie frames show an empty cube outline despite correct data, so geometry and glyph rendering remain open under #71.
- **[review]** Observe a Rope Pulley at Y=65 with a Threshold Switch set to on at 65y and off at 64y. Lower its platform until the magnet stops at Y=59, check the Nixie changes from 100% to 95% and the lamp goes out, restart, then lift and verify 100% and the lamp. Server checks pass; verify the Y-unit readout, motion rendering and graphical controls in a real client. [Scenario](../tests/scenarios/create-threshold-pulley.txt)
- **[review]** Attach a Display Link to a Smart Observer facing a hopper, select Count Items, add mixed items and apply an iron filter. Verify the count changes without removing items, and restart. Replace the observed hopper with a fluid tank, select Fluid Amount and change the filter to match water. The server scenario verifies 93 total, 81/86 filtered, then 0/1000/2000 mB across restart; verify the real client display. [Scenario](../tests/scenarios/create-display-observer.txt)
- **[review]** Attach a Display Link to a Smart Observer watching a chest and select Read Package Address. Insert ordinary items and two packages with distinct addresses; expect the first package's address. Apply a wildcard Package Filter to select the second address, remove that package to clear the line, then replace the chest with a driven Chain Conveyor and place a matching package on its loop. Restart while the package is looping. Check the displayed glyphs, label and filter plate in a real client. [Scenario](../tests/scenarios/create-display-package-address.txt)
- **[review]** Configure Max Enchanting Cost on a Display Link attached to an enchanting table. With no shelves expect a random third-slot cost of 1–8; with 15 or more transmitting shelves expect 30. Obstruct the gap to three shelves and confirm the reduced cost, restore the gap and restart. Check the label and glyphs in a real client. Direct placement against the interactive table depends on #480; the server fixture isolates the source calculation. [Scenario](../tests/scenarios/create-display-enchanting.txt)
- **[review]** Attach a Display Link to a non-controller Fluid Tank member of a formed boiler. Select Boiler Status on a driven 2×2 Display Board; verify its header and three labelled wide-pixel bars, heat changes and restart, then remove a board row and verify the two-line insufficient-space message. Inspect the actual flap glyphs and gap between labels and bars in a real client. [Scenario](../tests/scenarios/create-display-boiler.txt)
- **[review]** Assemble a three-floor elevator with a Display Link attached to a lower contact and a sign or Nixie target. Choose Current Floor; call the top and observe 0, 1, 2 while travelling, restart and call the lower floor to observe 2, 1, 0. Check the actual text and update timing. [Scenario](../tests/scenarios/create-display-elevator-floor.txt)
- **[review]** Attach Threshold Switches to the primary and unpowered passive mirror of a two-pulley elevator at Y=108. Verify the primary reports 101y then 105y as the cabin travels from Y=100 to Y=104; the passive mirror retains its own 108y observable. Restart, click the mirror to disassemble, and verify both readings reset to 108y including after a second restart. Server scenario passes; check the actual client readout and cable rendering. [Scenario](../tests/scenarios/create-threshold-elevator.txt)
- **[review]** Bind separate Display Links on Andesite and Brass Tunnels to signs and choose Accumulate Items. Send a five-item stack through both; restart, power one link, send three more items, then remove power. The server verifies counts 5/5, 5/8 and 0/8 and unchanged delivery. Check labels, visible digits, pulse timing and link inhibition in a real client. [Scenario](../tests/scenarios/create-display-tunnel-count.txt)
- **[review]** Select Item Throughput on both tunnel materials, send spaced stacks, switch between seconds, minutes and hours, and restart. Check the rate on signs, decay to zero after inactivity, and that powering one link suppresses new samples. The fresh/restart server scenario passes; verify visible formatting and update timing in a real client. [Scenario](../tests/scenarios/create-display-tunnel-throughput.txt)
- **[review]** Open a Creative Motor value box on a perpendicular face, select reverse rotation and a speed, then copy its setting with a clipboard. Confirm the shaft rotates in the selected direction, the copied value survives placement and restart, and the menu cannot overwrite a newer setting. The companion menu is server-tested; the original graphical value box, scroll board and feedback sounds still need client parity. [Scenario](../tests/scenarios/create-value-settings.txt)
- **[review]** Link two Factory Gauge panels to a Display Link, target a powered 2×2 board, and select Factory Gauge Status and Full Number. Check the panel order, status colors, item names, numeric formatting and persistence. Server assertions pass across restart; visible flap layout and glyphs remain pending. With a compatible add-on installed, also check its registered source modes, labels and output on the selected target.
- **[review]** Bind a Smart Observer watching a hopper to a powered 2x2 Display Board; choose List Items - Full Number. Put 25 and 20 identically named iron ingots and 40 differently named ingots in separate slots. Confirm descending merged counts, manual final row and a second link on line 3; restart, remove the second link and shrink the list. Replace hopper with a filled fluid tank and switch between shortened and full-number fluid lists. Server scenario checks persisted components, stale-row clearing and reservation behavior; verify numeric layout, actual glyphs, sign localization and Nixie rendering with a real client. [Scenario](../tests/scenarios/create-display-lists.txt)
- **[review]** With a stick in the main hand, apply offhand blue dye and glow ink to an unpowered Display Board, then drive it and use an offhand name tag and selected clipboard page on different lines. Check the dye, glow, clipped text, unchanged offhand items and restart; verify visual appearance on an actual client. [Scenario](../tests/scenarios/create-display-board-offhand.txt)
- **[review]** Build a 2×2 Display Board, drive it using an adjacent small cog at 64 RPM, name a line with a name tag, dye it blue, and use glow ink. Link a Target block to the board and change its signal. Verify the board frame and mounting, then stop the drive and split the bottom row. The server scenario verifies controller selection, speed gating, line data and restart persistence; flap glyph rendering remains a client gap. [Scenario](../tests/scenarios/create-display-board.txt)
- **[review]** With a driven board, edit a linked redstone source label to P, switch to Progress Bar, and raise the signal to 15. Expect a separate alphabet label section and wide pixel value section with four filled flaps. Restart, clear the label and switch back to numeric; check numeric Nixie text uses numeric flaps too. The server verifies section data and restart; compare the actual flap animation, spacing and glyphs with Create 6.0.10. [Board scenario](../tests/scenarios/create-display-board.txt)
- **[review]** Once the Additions provider adopts the layout flags (#67), link a charged Modular Accumulator to a driven Display Board. Switch between progress bar, percentage and energy text, with and without a label. Expect wide pixel, numeric and default alphabet sections respectively, and the same selection after restart. Check the visible glyphs and spacing; the external provider's live board scenario remains pending.
- **[auto]** Ring Peculiar and Haunted Bells on valid faces and check the vanilla Bells Rung statistic increases by one per successful strike. A vertical strike, cooldown rejection, and automatic redstone ring must leave it unchanged. Restart and confirm the saved count. The server scenario verifies the statistic; the Statistics screen presentation and custom soul effects remain client checks. [Scenario](../tests/scenarios/create-large-bells.txt)
- **[review]** Watch a joined three-member Item Vault with a Smart Observer, display counts and lists, then split the vault. Replace the watched block with a Toolbox, change the filter to reject its stored items, and replace it with a Creative Crate supplying the matching item. Check count/list changes, the crate's full-stack sample, and clearing the sample after restart. The server verifies these inventory reads and conservation; check the visual observer filter and board text. [Scenario](../tests/scenarios/create-display-owned-storage.txt)
- **[review]** Use a written clipboard with multiple entries and newline-separated text on the second line of the powered board. Expect the last-viewed page to fill successive lines without overwriting the first line or consuming the clipboard; overflow is ignored. Repeat while stopped and after restart. The server scenario verifies literal multiline import; translated/dynamic text and visual glyphs remain unverified. [Scenario](../tests/scenarios/create-display-board-clipboard.txt)

## Create sneak-wrench pickup ([issue #65](https://github.com/devmogged/moddedMC-rust/issues/65))

- **[auto]** In Survival, sneak-use a wrench on a Shaft, Gearbox, Mechanical Press, Redstone Link, White Sail and Fluid Pipe. Expect each block to vanish with the wrench removal sound and its item to go into your inventory, with no item entity on the ground. Repeat in Creative and expect the block removed and no item given. Sneak-use the wrench on stone and expect nothing to happen.

## Create wrench rotation

- **[review]** Power a Shaft from a Creative Motor and use a wrench on the shaft's top face. Expect it to turn sideways with the wrench rotate sound and stop; use it again and expect it to spin. Wrench an Encased Fan, Mechanical Press and Mechanical Pump from the top, a sail from the side, a Deployer's side and a Mechanical Saw from above. Expect each model to turn the way Create's would (the pump flips, the saw blade flips on the floor and ceiling). Wrench Andesite Casing and expect nothing to happen and no arm swing. The Deployer front pole switches between Use and Punch instead of rotating the block; the [real-client scenario](../tests/client/create-deployer-native.txt) covers this interaction, native placement and mining, both hand models, redstone locking, absence of a network player, and restart persistence.

## Create stationary sliding and folding doors (engine `ecd25fd61`)

- **[auto]** Craft one of each door and place them. Expect both halves to match in facing and material. Work up to a low ceiling and expect placement to be refused when the upper space is occupied.
- **[review]** Put two Andesite Doors side by side with their hinges on the outside. Use one upper half and expect both doorways to open. Wire a lever at either height on either door and expect both doorways to follow redstone edges. Restart with the lever on and expect the doors to remain open.
- **[auto]** Throw a wind charge at a single unpowered Train Door and expect it to toggle. Break the upper half with a pickaxe in Survival and expect both halves to disappear and one item to drop. Re-place it and sneak-use the wrench on the lower half. Expect one door in inventory.
- **[review]** Place vanilla Waxed Copper and Waxed Weathered Copper Doors beside the Create doors. Expect the vanilla doors to keep their copper models when they open and close. [Issue #66](https://github.com/devmogged/moddedMC-rust/issues/66)

## Create mounted sliding doors and extended outlines

- **[review]** With the companion, open an Andesite Door. Aim at the part of its outline that extends into the neighboring cell and expect the crosshair to select the original door. Hold a solid block between the camera and the door and expect the nearer hit to win.
- **[review]** Make an opposing-hinge pair of Andesite Doors on an upward Mechanical Bearing. Glue the lower halves, start the bearing slowly, and use either half. Expect all four halves to open. Restart while it turns and expect the same open state. Stop the bearing and expect both doors to return with their open state and original hinges.
- **[review]** Mount a closed Andesite Door on an east-facing Mechanical Bearing, rotate it through a quarter turn, and stop the bearing. Expect both halves to break and one door item to drop. Save and rejoin before collecting it. Expect the one drop to remain and the halves to stay gone.
- **[review]** Stand at the edge of an open Train Door and walk into its neighboring cell. Expect the extended collision to follow the door. Station control checks will follow that implementation. [Issue #66](https://github.com/devmogged/moddedMC-rust/issues/66)

## Create sliding and folding door panels

- **[review]** Place all five doors with both hinge directions and check them from both sides. Expect Andesite and Copper to fold in two hinged panels, and Brass, Framed Glass and Train to slide toward their hinges. Watch a door close, then reopen it during travel. Expect the panels to reverse from their current position and the closed block model to appear when the doors settle.
- **[review]** Power opposite-hinge pairs at either height. Expect both doors to move together with no gap between the upper and lower sections. Open the doors, leave tracking range and return after a restart. Expect one set of visible panels per doorway without a second static model.
- **[review]** Assemble a train with an Andesite Door. Open and close it while docked. Expect the travel to take about as long as a stationary door, with one closing sound. Restart while it is open and expect the panels to return at the open position.
- **[review]** Open a folding pair on a slowly rotating Mechanical Bearing. Expect the panels to move with the bearing, including while closing. Restart while the doors are open, stop the bearing upright, and expect the open panel positions to survive disassembly. [Issue #66](https://github.com/devmogged/moddedMC-rust/issues/66)

## Create: New Age 1.2.0 - owner client acceptance (#68)

- **[auto]** The [full Ponder run](../tests/client/ponder-create-new-age-all.txt) passed 445 steps covering eight scene families. The focused energiser beam, filter slot, reactor flaps, scene effects and stressometer checks also passed. These runs used local release assets on 26.3 with server `6d812d18d7`, Create `befd10ca8b`, New Age `785f456844` and Enchantment Industry `e141a4a456` (SHA-256 prefixes).
- **[auto]** The [machine goggles check](../tests/client/create-new-age-goggles-machines.txt) passed all 117 steps on 26.3 after fixing a recursive client lookup for logical block shapes. The run used companion `15a925d6d8`, server `b917a0487a`, Create `9de3b36995`, New Age `6cf3a9e175` and Enchantment Industry `fb90a2b7eb` with local release assets.
- **[auto]** The [street light](../tests/client/create-new-age-live-street-light.txt) now lights the neighboring glass across a chunk edge and goes dark when switched off. The [generator coils](../tests/client/create-new-age-initial-display-light.txt) return to full daylight after enclosure and restart. Both isolated 26.3 runs passed all 54 and 71 steps respectively.
- **[auto]** The [machine scene](../tests/client/create-new-age-machine-models.txt) passed all 280 steps with local release art. It checks motor tiers, extensions, energisers and Stirling axes across initial daylight, darkness, reopening and restart. It sampled 32 baked bodies and 20 display bodies. Moving parts still require their own display.

- **[auto]** [Clipboard copy and paste](../tests/client/create-new-age-clipboard-paste.txt)
  passed 98 checks on the 26.3 companion. It checks signed motor speed,
  extension step conversion, street-light settings, and persistence after restart.

All checks below are **pending owner real-client verification**. Native runtime and restart evidence is in [create-addons.md](https://github.com/devmogged/moddedMC-rust/blob/775113bd1f91d048b1f580647cab7483f46c5588/docs/ws/create-addons.md); a bot receiving packets does not prove rendering or audible playback. Compare against the exact NeoForge 1.2.0 release with Create 6.0.10. Report failures to [#68](https://github.com/devmogged/moddedMC-rust/issues/68), linking the follow-up issue when known.

### Setup, content and survival
- [ ] **[review]** Start a combined server with the exact original Create and New Age JAR paths in MODDEDMC_ASSET_JARS (platform path separator); join on official Java 26.3 with the companion and accept the pack. Expect a successful handshake, no placeholder assets, all 36 blocks and 18 standalone items visible, correct names, icons, tooltips and textures, and no carrier-model leaks. Compare the inventory and placed appearance to NeoForge.
- [ ] **[review]** Place each block on every supported face/axis, inspect outline, walk/jump against it, mine with and without the release tool, and compare drops, hardness, placement and break sounds. Expect the release outline/collision, material and drop rules; flag rounded street-light/rod shapes and context-dependent energiser collision under #568. Repeat the four wire storage blocks (copper sounds), street light (lantern), lamp post (netherite) and connector (stone); expect the original sounds.
- [ ] **[review]** Craft the 33 ordinary released recipes, check all 55 recipe files in the appropriate crafting/processing UI, and acquire thorium, copper ingot, heat pipe and Create copper sheet naturally. Expect the release outputs and recipe-book notifications; reopen after restart and expect persistence. Automatic copper-sheet tag criteria remain pending #543; do not manually grant them in this check.
- [ ] **[review]** Explore newly generated chunks at the scenario seed and different heights/biomes, mine magnetite and thorium with the appropriate tools, and restart. Expect correctly textured ores, release-like placement and drops, persistence; exact distribution and Create ore config filter remain #578.

### Wiring, lights and generators
- [ ] **[review]** Place connectors in six facings and wire storage blocks on three axes, connect all four wire materials in both directions; inspect from different angles and chunks. Expect exact item/connector textures, reciprocal links, center anchors (street light 1/16 offsets), correct sag, no orphan/duplicate displays; current segmented wire projection is an approximation.
- [ ] **[review]** Hold each wire in main/offhand, aim at valid and already-connected connectors, the source, obstructed faces and distant targets; change interaction reach, camera mode, slots and dimension. Expect first-person-only viewer-private textured preview with source/target snapping, red at configured limit, none beyond twice limit or on invalid target, main-hand priority; no effect for other players. Dust preview is current fallback; exact outline, creative reach and camera suppression are #394/#576.
- [ ] **[review]** Bind a selected wire then break its endpoint or exceed distance. Expect one unbind notification/sound, retained stack count and unrelated metadata; restart and expect no stale link. Wrench a connected connector, expect pull/inert toggle without link loss; remove endpoint or sneak-wrench, expect exact refund once and both displays removed. Verify normal street-light wrench is a no-op.
- [ ] **[review]** Supply power, set street-light levels 1, 5, 10, 15, remove power, then restart. Expect released brightness/mesh ranges and energy-dependent depletion, saved level. Stack lamp posts vertically and horizontally, wrench every arm. Expect matching caps, collars, reciprocal horizontal arm toggles and no vertical toggle, release collision and wrench sound.
- [ ] **[review]** Build coil/brush arrangements in all axes, with each magnet tier and different coil counts; place magnets normally and sneaking, with occupied/replaceable ring positions. Expect correct assistance order, inventory consumption, ghost/placement cues (#576), signed rotation and magnet-dependent generation. At default 64 RPM use the recorded 45 FE/t reference rig; compare configured 48 FE/t rig. Inspect octagonal cage, winding UVs and tube shoulders; 32 tapered faces remain approximations.
- [ ] **[auto]** Run `tests/client/composite-stationary-energy.txt` (#470): join with Create, Additions, New Age and RS, connect two faces of one RS controller using actual client input, check model identities, two read-only 750 FE quotes, exact finite-source debit, full-store rejection, reconnect/restart and refill. Inspect the two wire screenshots; full carrier appearance parity remains a separate visual check (#1472).
- [x] **[auto]** The seven-package workspace run passed `create-new-age-composite-energy`, `create-new-age-foreign-pull`, `refinedstorage-composite-energy`, `ws4-createaddition-foreign-wire-route`, `ws4-createaddition-mounted-energy-quote` and `create-new-age-brush-foreign-pull` for cross-owner routing, aliases, source settlement, disconnection, motor removal and restart. Cross-owner crash-atomic settlement remains #577.

### Motors, controls and energising
- [ ] **[review]** Place all motor and extension tiers, apply power, reverse direction, redstone-disable and drain storage; wrench on all legal and illegal faces. Expect matching models, signed speed, tier/extension stress and FE limits, no power/no rotation, release sounds and correct reattachment. Seed the #558 configuration fixture; expect 32 RPM clamp, 22,000 FE capacity, 1,536 SU and 48 FE/t consumption in its configured rig, persistent through restart.
- [ ] **[review]** Use the empty-hand fallback on left/right eligible faces and sneak for larger steps; then try release wrench-gated scroll boxes, clipboard copy/paste and Engineer's Goggles on motor, extension, street light and thermal/energy machines. Expect exact value limits, orientations, labels, units, current value, saved state and no unintended mining; shared scroll/clipboard and goggles are pending #71/#332/#563/#576.
- [ ] **[review]** Test each energiser tier on a depot and moving belt at positive, zero and negative speed. Feed a two-item iron or gold stack with insufficient then sufficient FE; expect starvation hold, exact conversion/FE debit, one completion sound and six glow particles, release head/shaft animation, no duplicate displays. Restart while held, then finish; expect the same reserved energy/input and cleanup. Compare all six standalone recipes, four sequenced assemblies and optional chargeable items; expect correct outputs and persistence.
- [ ] **[review]** Sneak-wrench every kinetic tier and thermal block in survival and creative, including a powered or loaded machine, then reconnect. Expect correct pickup/contents, no duplication, no creative item drop, same-axis or illegal-face no-op and release wrench sound.
- [x] **[auto]** `tests/client/create-new-age-reactor-wrench-pickup.txt` (#309): PASS 88/88, real 26.3 client run `run-000001a251ad9340-ff28a8e71fe441dab852ab595b5f16da` with the Create 6.0.10 and New Age 1.2.0 release asset jars. Active rod remains intact and accepts ordinary offhand placement, inactive survival pickup yields one rod, inactive creative pickup yields no extra rod, and adventure cannot pick it up. Inspected textured rod and recovered item, adjacent dirt and removal screenshots; exact artifacts recorded on #309.
- [x] **[auto]** `tests/client/create-luminous-machine-placement.txt` (#2500): PASS 85/85, real 26.3 client run `run-000001a2522397ae-549e1ff96e624a79adeac3d7816c95a0` with both exact release asset jars. Heater, street light and both lit burner variants retained their cells during survival placement; four adjacent dirt blocks consumed exactly four items. Initial emission probes passed (heater/regular/soul adjacent glass 3/11/8; street light 15), models matched, no render errors. Inspected eight screenshots showing the textured machines, orange/cyan flames and dirt placement. Live lighting updates are covered separately below (#2529).
- [x] **[auto]** `tests/client/create-lit-burner-outline.txt` (#2532): PASS 79/79, real 26.3 client run `run-000001a252f7523c-0a2529b8e7444d118585e6ddf2ebc096` on production commit `43bfa6e385` and scenario `457a74adf1` (Windows preview 47944916306, server SHA256 `1B70F4DFFD5AD98024894BCD26A6B9F500E543BBD909577587304148ED640FA4`). Both Create 6.0.10 lit burner variants hit the inset upper cage at 2.5625 blocks, miss outside the inset, stop survival movement at the exact inset and allow the side path. The vanilla detector retains its low outline; restart/reconnect preserves both picks, with no render errors. Inspected the orange and cyan flame screenshots; complete artifact hashes and report are on #2532.
- [x] **[auto]** `tests/client/create-new-age-live-street-light.txt` (#2529): PASS 54/54, real 26.3 client run `run-000001a253ef89bc-be89af9e8365419cbc18e29129b1b396` with exact Create 6.0.10 and New Age 1.2.0 asset jars, Windows preview 47977144691 (production `a70514fb5d`, merged engine `2307c397c`, server SHA256 `64C4AA815DCCCEC9A03D58D1E863FC8053C806F63A277AB1501B3D25F9F79419`). At x=15 the street light changed unlit → lit_15 → unlit with client block light 0 → 15 → 0. Glass at x=14 and x=16 each read 0 → 14 → 0 in the same connection; all sky-light probes remained 15. Inspected all three screenshots: the textured lamp lights the neighboring glass and floor and the scene darkens again on depletion. No render errors; in-world frame/JVM metrics, disconnect and clean stop passed. The same integrated binary passed `tests/client/create-new-age-initial-display-light.txt` 71/71 (run `run-000001a253e933f4-d4a7cf5688b74817b2287c96fb585cae`), including roof closure/reopening and restart. All four display captures inspected. Exact reports and package hashes are recorded on #2529; earlier candidate passed 52/52, and the final binary's initial teardown-only failure is tracked separately in #2599. This verifies live light delivery, separate from the broader owner checklist above.

### Heat and nuclear
- [ ] **[review]** Place pipes (plain, encased, reactor-encased), heater, Stirling and pumps in all supported orientations, including each of six pump arms and combinations of neighbors. Expect exact center/arm/casing meshes for all 384 pump states, correct normal/sneak facing, no visual/collision divergence, pipe heating/cooling and aligned pump transfer; opposed pumps reject transfer. Wrench same-axis and other-axis, expect release no-op/rotation and saved heat. Cross chunk borders and restart.
- [ ] **[review]** Place both solar plates in clear day, partial shade, night and weather, then restart. Expect original heat generation, saved heat/last fields and correct visible model. Heat a basin/mixer/boiler with each heater level; expect correct release thresholds, light and heat transfer.
- [ ] **[review]** Heat a Stirling engine through cold, 16 RPM and 32 RPM conditions; inspect all axes, coast-down and sign. Expect correct shaft, separate 0.2-scale flywheel, 1/64 chase and rotation, no double display after reconnect, cleanup on break. 132 flywheel faces preserve release UVs/geometry; 32 nonrectangular faces are strip approximations.
- [ ] **[review]** Place reactor casing/glass, rods, vents and fuel acceptors in all orientations; feed and extract fuel with hopper, hand and wrench. Expect original active lighting, fuel distribution, vent heat extraction and saved heat/fuel/metadata. Wrench and pick up inactive rods and loaded acceptors; active rods remain intact; no duplication.
- [ ] **[review]** Compare inactive break, active survival/creative break and overheating in an isolated test world. Expect inactive safe drops, active no drops and native explosion/corium, glass destroyed and obsidian retained, correct explosion audio/particles. Place molten corium on weak vs strong support; expect erosion only where appropriate. Observe falling entity after support removal and through restart mid-fall; expect molten landing state and stationary solid corium.
- [ ] **[review]** Expose a survival player/mob near active rod and molten/solid corium, then use complete shielding, a glass barrier, full leather hazmat, missing boots and creative mode. Expect release ranges (solid 8, molten 20), correct immunity/exposure, nausea/fatigue, periodic damage, curing and expiry; check actual Geiger audio at volume 0.75 with pitch variation, subtitles and icon/particles (#385/#576). Verify after restart; actual custom sound packet is already headless verified (#573).

### Persistence, performance and remaining checks
- [ ] **[review]** Reconnect, cross tracking/chunk boundaries, stop/start while running, remove each display-backed block, and build a dense coil/wire/motor array. Expect identical state, single tracked visuals, no leaking entities, stable animation and no missing carrier models. Record measured TPS/MSPT and client issues rather than inferring performance from small fixtures.
- [ ] **[auto]** Record actual pass/fail and screenshots/sound observations on #68 for every section; expect all discrepancies assigned to #394, #563, #568, #309, #385, #470, #543, #576, #577 or #578 as appropriate. Do not close the parent from a successful startup alone.

## Standalone Fabric companion (`8b75fdad`)

- **[review]** Create a clean Minecraft Java 26.3 profile with Fabric Loader 0.20.1 and the packaged companion as its only mod. Start the profile and expect it to reach the main menu. Join a server running Create, accept the server pack, and open Creative inventory. Expect a Server Mods tab populated with the server's registered items. [Issue #53](https://github.com/devmogged/moddedMC-rust/issues/53) **[manual]** companion-only startup must be verified without loading testkit; a person can inspect the isolated companion-only run until a testkit-free smoke path exists.

## Create windmill display interpolation (benchmark `6b6df2ab`)

- **[review]** Join with the Java 26.3 companion. Build a 25 by 40 sheet of slime blocks on an upward Windmill Bearing, replace eight slime blocks with white wool, and start it. Watch a far corner through a full turn at 1 RPM. Expect steady movement through the 360-degree crossing, with the blocks staying aligned.
- **[review]** Walk into tracking range while the windmill turns, then reconnect. Expect the visible blocks to settle into the same rotation without a recurring jump. Stand on the outer edge and expect the windmill to carry you without slipping through it.
- **[review]** Reverse it with the wrench, stop it, and start it again. Expect an immediate change of direction and the displays to clear when the blocks return. Restart the server while it turns and expect the rotation to resume in the saved direction. [Windmill fixture](../tests/bench/p1-create-windmill-1000.txt)

## Create automatic train and elevator doors

- **[review]** Assemble a train with doors on both sides. Leave the station on All and expect the doors to open when the train docks. Use a Wrench on the station and select one compass direction. Expect only the doors on that side of the train in the world to open. Turn the train around and repeat.
- **[auto]** Close an open door by hand without changing the station setting. Expect it to stay closed across restart. Drive away and stop at another station set to All. Expect the doors to open on arrival.
- **[auto]** Use an Elevator Contact to set its floor to None. Call the elevator to that floor and expect its doors to stay closed. Call it to a floor set to All with a stock door next to the doorway. Expect both the mounted door and the landing door to open when the elevator arrives. Restart and check that both floor settings persist. [Issue #66](https://github.com/devmogged/moddedMC-rust/issues/66)

## Create Rotation Speed Controller bracket

- **[review]** Mount a horizontal Large Cogwheel on a Rotation Speed Controller on the X axis. Repeat on Z. Expect one stationary brass bracket in the cogwheel's block, aligned with the controller, while the shaft and cogwheel turn. Restart and expect the bracket to return in both orientations.
- **[review]** Remove the cogwheel and expect its bracket to disappear. Put a vertical Large Cogwheel above the controller and expect no bracket. Break the controller under a horizontal cogwheel and expect its bracket to disappear. [Scenario](../tests/scenarios/create-speed-controller.txt) [Issue #20](https://github.com/devmogged/moddedMC-rust/issues/20)

## Create Wooden and Metal Brackets

- **[review]** Craft both bracket materials, then apply them to shafts, small and large cogwheels, straight Fluid Pipes and Glass Fluid Pipes on different axes. Expect the correct wall or ground model and material on the clicked side. Click the end of a shaft while looking across it and expect the bracket on the side facing you.
- **[review]** Replace a mounted bracket in Survival and expect the old one back. Use a plain Wrench and expect the bracket to come off while the shaft keeps its axis. Break a bracketed cogwheel and expect its bracket as a separate drop. In Creative, expect no item consumption or wrench refund.
- **[review]** Place a pipe beside the closed side of a bracketed pipe and expect the pair to stay disconnected. Wrench the bracket off and expect the two pipes to connect.
- **[review]** Mount a bracketed shaft on a Mechanical Bearing. Expect the bracket to move with the assembly and return after restart. Stop the bearing after a quarter turn and expect the restored bracket on the turned shaft, with one visible model. [Scenario](../tests/scenarios/create-brackets.txt)

## Create Fluid Pipe wrench and casing

- **[review]** Use a Wrench on the end of a straight Fluid Pipe and expect it to stay copper. Use the Wrench on the side and expect a glass pipe along the same axis. Wrench it again and expect the original pipe. Repeat underwater and expect the pipe to stay waterlogged through both conversions.
- **[review]** Wrench an elbow off-center on its top face and expect the glass pipe to follow the axis nearest the hit. Apply a Copper Casing to regular and glass pipes while pumping water between tanks. Expect the new casing appearance, the held casing to remain in the hotbar, and the water to reach the receiving tank. Restart and wrench the casing off. Expect the connections and the tank contents to hold. [Scenario](../tests/scenarios/create-pipe-wrench.txt)

## Create Smart Fluid Pipe (`6f13471f`)

- **[review]** Craft a Smart Fluid Pipe from a Brass Sheet, Fluid Pipe, and Electron Tube. Place it between a pump and a tank. Try a straight run along each axis and a ceiling placement. Expect the pipe bore and filter plate to align with the line and its mounting face.
- **[review]** Pump water toward another tank and right-click the filter plate with a Lava Bucket. Expect the preview to show the bucket, the item to remain in your hand, and the destination tank to stay empty. Restart and expect the sample and blocked flow to persist. Replace it with a Water Bucket and expect the entire source volume to reach the destination. Install a List Filter in Survival and expect it to leave your inventory. Click the plate again with an empty hand and expect that filter back.
- **[review]** Place another pipe in source water and wrench it from above. Expect the filter plate to turn and the pipe to retain its water. Check the plate and pipe bounds from each side. [Scenario](../tests/scenarios/create-smart-fluid-pipe.txt)

## Create mounted Smart Fluid Pipe (`564385ba`)

- **[review]** Attach a waterlogged Smart Fluid Pipe to the side of a Mechanical Bearing's support block and set a Lava Bucket sample. Start the bearing. Expect the pipe and sample to rotate with the support, with the source water left in place.
- **[review]** Restart while it is turning, then let it land after a quarter turn. Expect one sample at the rotated filter plate and the saved filter to stay active. [Scenario](../tests/scenarios/create-mounted-smart-fluid-pipe.txt)

## Create Mechanical Pump (`6c42ddf3`, `0654976d`, `8f98f7d9`)

- **[review]** Set a vertical Mechanical Pump beside a flat walkway. Walk past its outer edge and expect to pass when your feet overlap only the outer two pixels of the block. Place an east-facing pump and walk into that same space on its east end. Expect the pipe end to stop you. Restart and repeat both checks. [Scenario](../tests/scenarios/create-mechanical-pump-collision.txt)
- **[review]** Drive a vertical pump and an east-facing pump from the side with matching cogwheels at 16 RPM. Expect each housing to line up with the pipe and its copper cog to turn around that pipe's axis. Disconnect power and expect the cog to stop while remaining visible. Restore power and restart. Expect one cog per pump, turning again. [Scenario](../tests/scenarios/create-mechanical-pump-display.txt)
- **[review]** Mount an upward, waterlogged pump on an east-facing Mechanical Bearing. Start the bearing and expect the pump and its idle cog to tilt together, leaving source water behind. Restart while moving, clear the source water and stop after a quarter turn. Expect a dry, south-facing pump with one cog. Mesh it with a Z-axis Cogwheel and expect it to turn around the new pipe axis. [Scenario](../tests/scenarios/create-mounted-mechanical-pump.txt)

## Create Fluid Valve pointer (`a6e76c6c`)

- **[review]** Place a Fluid Valve on a vertical pipe. Drive its shaft slowly in the positive direction and expect the pointer to turn a quarter turn on the valve face. Expect the housing and fluid flow to switch when it reaches the open position. Reverse the shaft and expect the pointer to return before flow stops.
- **[review]** Repeat with the valve facing up and down on a horizontal pipe. Check that the pointer lies against both faces of the housing and lines up with the pipe in the open position. Stop the shaft with the valve open and restart. Expect one pointer in the same position. Break the valve and expect the pointer to disappear. [Scenario](../tests/scenarios/create-fluid-valve.txt)

## Create mounted Fluid Valves (`067c0eb78`)

- **[review]** Open a waterlogged Fluid Valve and assemble it on a horizontal Mechanical Bearing facing along the valve handle. Expect the source water to stay in place and the housing, idle shaft and open pointer to tip together. Restart while it turns and expect each part to return once, in the same orientation relative to the valve.
- **[review]** Stop the bearing at a quarter turn. Expect the valve to take on the destination water and the shaft to line up with the rotated pipe body. Connect reverse power to the new shaft axis and expect the pointer to close the valve. [Scenario](../tests/scenarios/create-mounted-fluid-valve.txt)
- **[review]** Start the bearing while the valve is opening. Expect the pointer to hold its current angle while moving. Restart while it turns and expect the pointer to return at that angle. [Scenario](../tests/scenarios/create-mounted-fluid-valve-live-pointer.txt)

## Create mounted fluid pipes (`abf8da7e`)

- **[review]** Glue a line of regular, glass and encased pipes to an upward Mechanical Bearing. Apply a bracket to the regular pipe and waterlog it. Start the bearing and expect the bracket to move with the pipe while the source water stays behind. Restart while it turns. Expect the glass window and bracket to return with the assembly. Check for stray bracket drops.

## Create regular Fluid Pipe bodies (`98f8bde80`)

- **[review]** Build a straight run, elbow, tee and four-way junction from regular Fluid Pipes. Compare their center geometry with Create 6.0.10 and expect the casing to appear when three or more ports lie in one plane. Rotate the same assembly on a bearing and restart while it moves. Expect the pipe bodies to keep their geometry and orientation.
- **[review]** Place matching attached and loose vanilla tripwires through the pipe area, then walk through an attached line. Expect the hooks to power and the string to retain its color, direction and height. All 32 visible vanilla tripwire combinations were compared to the Java 26.3 asset definitions. [Pipe scenario](../tests/scenarios/create-mounted-pipes.txt)

## Create Encased Fluid Pipe bodies (`1b2f78b44`)

- **[review]** Apply Copper Casing to a straight run, elbow and junction of Fluid Pipes. Expect a recessed port on each connected face and a flat copper panel on the other faces. Rotate the assembly across a horizontal bearing, restart while it moves, and land it. Expect the same panels to follow each connection. [Pipe scenario](../tests/scenarios/create-mounted-pipes.txt)
- **[review]** Trigger an ordinary sculk sensor, let it cool, and compare its tendrils and waterlogging with the official 26.3 server. Toggle a daylight detector between both modes and expect its model, signal and inversion to match.

## Create Encased Fluid Pipe drains (`c4aa0126b`)

- **[review]** Attach a Fluid Tank to an open face of an Encased Fluid Pipe. Expect the drain and its connector to appear at the tank. Glue both blocks onto a bearing and restart while it turns. Expect one fitting on the same face. Stop at a quarter turn and check the fitting on the new face, then break the tank and expect the fitting to disappear. [Scenario](../tests/scenarios/create-encased-pipe-drain.txt)

## Create Mechanical Pump drains (`3e1347ca1`)

- **[review]** Put a Fluid Tank against each end of a Mechanical Pump in turn. Expect a drain and its connector at the tank. Move the tank to a side perpendicular to the pump axis and expect no fitting there. Glue the pump and a tank to a horizontal bearing, start it, then restart the server. Expect one fitting to follow the pump beside the tank. Stop the bearing at a quarter turn, then break the tank. Expect the fitting to appear on the rotated end after landing and disappear when the tank breaks. [Scenario](../tests/scenarios/create-mechanical-pump-drains.txt)

## Create regular Fluid Pipe fittings

- **[review]** Place an isolated straight Fluid Pipe, then extend it by one pipe. Expect the open ends to keep their rims and the touching ends to meet at plain connectors. Build an elbow and tee and expect detailed connector arms at their ports. Attach a Fluid Tank and expect a drain in place of the rim. Point a Mechanical Pump into a pipe and expect a detailed connector at the pump with no rim. Compare the textures to Create 6.0.10.
- **[review]** Glue a straight pipe and its tank to a horizontal bearing, leaving an adjacent pipe outside the glue. Start the bearing and restart while it turns. Expect a drain to follow the tank and a rim to appear on the disconnected moving end. Stop at a quarter turn and remove the tank. Expect a rim in place of the drain at the rotated opening. [Scenario](../tests/scenarios/create-regular-pipe-fittings.txt)

## Create straight fluid pipe fittings (`b7bdb47c`)

- **[review]** Place a Glass Fluid Pipe with both ends open and expect a copper rim at each end. Attach a Fluid Tank to one end and point the front of a Mechanical Pump at the other. Expect a drain fitting beside the tank and a flush connection at the pump. Remove the tank and expect the open-end rim to return.
- **[review]** Join a Smart Fluid Pipe to a matching Glass Fluid Pipe. Expect their shared rim on the Smart Fluid Pipe side. Place a Fluid Valve with an open end and a tank at the other end. Expect a drain beside the tank. Restart and expect the same fittings. [Scenario](../tests/scenarios/create-straight-pipe-fittings.txt)
- **[review]** Put a Glass Fluid Pipe between a regular pipe and an encased pipe on a bearing. Expect a rim beside the encased pipe and a flush join beside the regular pipe. Start the bearing and restart while moving. Expect the rim to stay on the same end. Stop after a quarter turn and check that the rim follows the landed pipe. [Scenario](../tests/scenarios/create-mounted-pipes.txt)
- **[review]** Stop near a quarter turn. Expect the line and the regular pipe's bracket to land on the new axis. Stop a dry glass pipe in a water source and expect it to waterlog. Pump one bucket of water through the landed line and expect the input tank to empty and the output tank to gain one bucket. The bot verified these states and amounts. Regular and encased pipe models still use simplified geometry. [Scenario](../tests/scenarios/create-mounted-pipes.txt)

## Create mounted chain drives (`8c02fd19`)

- **[review]** Glue two Encased Chain Drives and a powered Adjustable Chain Gearshift to an upward Mechanical Bearing. Start the bearing and restart the server while it turns. Expect all three casings to come back in the moving assembly.
- **[review]** Stop near a quarter turn and expect the caps to swap as the chain lands on the new axis. Connect a motor to the Gearshift and a shaft to the far drive. Expect the shaft to match the input speed until you power the Gearshift with a Redstone Block. It should then run at twice the input speed. [Scenario](../tests/scenarios/create-mounted-chain-drive.txt)

## Create railway rebuild (`fcab9695`, `07101c69`)

- **[auto]** Build a long straight railway and a separate short line. Make two cuts in the long line and run `/railwaybuild` at one of its remaining ends. Expect the command to report four graphs. Restart and expect trains and stations on the independent line and each surviving segment to still recognize their track. [Scenario](../tests/scenarios/create-railway-rebuild.txt)
- **[auto]** Rejoin the track, then make both cuts in the same tick without running `/railwaybuild`. Expect the surviving lines to stay usable immediately and after restart. [Scenario](../tests/scenarios/create-railway-rebuild.txt)

## Create contraptions beside unrelated blocks (`7b328667`)

- **[review]** Put a stone block on a Mechanical Bearing and place dirt against its side. Start the bearing, restart while it is turning, and then stop it. Expect the stone to move and return while the dirt stays in place. [Scenario](../tests/scenarios/create-bearing-unglued-neighbor.txt)

## Create contraptions built from vanilla cubes (`bcbd3d7b`)

- **[review]** Glue dirt, blue concrete and an X-axis quartz pillar together on an upward Mechanical Bearing. Leave a furnace beside the arm. Start the bearing and restart while it is turning. Expect all three blocks to appear in the moving assembly and the furnace to stay in place.
- **[auto]** Stop near a quarter turn. Expect the arm to land on the new axis and the quartz pillar to face along it. [Scenario](../tests/scenarios/create-bearing-vanilla-blocks.txt)

## Create contraptions with vanilla slabs, stairs and fences (`2dfdd88f`)

- **[review]** Mount a waterlogged Oak Slab, waterlogged Stone Brick Stairs and an Oak Fence on an upward Mechanical Bearing. Start the bearing and expect the source water to stay behind. Restart while it is turning and expect all three moving shapes to return.
- **[auto]** Stop at a quarter turn with dry destinations. Expect the landed stair to face along its rotated axis and both partial blocks to be dry. Put an Oak Fence beside the landing cell and expect the pair to connect. Turn a single waterlogged slab and stop before the first quarter turn. Expect it to land back in its source water. [Scenario](../tests/scenarios/create-bearing-vanilla-partials.txt)

## Create contraptions with torches and ladders (`192e7842`)

- **[review]** Put a Torch on top of the block above a Mechanical Bearing, attach a Soul Wall Torch and a waterlogged Ladder to its sides, and place a Copper Wall Torch against a stationary block nearby. Start the bearing without glue. Expect the first three attachments to move, the ladder's source water to stay, and the Copper Wall Torch to remain in place. Expect no dropped Torch or Ladder items.
- **[review]** Restart while the bearing is turning and expect the attachments to remain visible. Remove the stationary torch from the landing cell and stop the bearing after a quarter turn. Expect the wall torch and ladder to return against the rotated sides of their supporting block. [Scenario](../tests/scenarios/create-bearing-vanilla-attachments.txt)

## Create Encased Cogwheels

- **[review]** Apply Andesite and Brass Casings to both sizes of cogwheel. Expect the casing plates to sit still while the gear and exposed shaft ends spin. Wrench an exposed end closed and expect that shaft to disappear and stop driving its neighbor while an adjacent meshed cog keeps turning.
- **[review]** Wrench a side to rotate the axis. Expect the exposed ends to follow the turn. Sneak-wrench to uncover the original cogwheel. Break a separate encased cogwheel and expect its matching uncased gear as the drop.
- **[review]** Put a brass encased large cogwheel with one visible shaft on a bearing. Expect the gear and shaft to travel with the casing and return after restart. Stop the bearing after a quarter turn and expect the shaft to emerge from the corresponding end. [Scenario](../tests/scenarios/create-encased-cogwheel.txt)

## Create Train Observer

- **[review]** Use a Train Observer item on a straight track and place it on a neighboring solid block. Expect the track marker to sit on the selected rail. Repeat on a slope and check that it follows the grade. Park a train across the selected point and expect the observer to change to its powered model and light an adjacent Redstone Lamp.
- **[review]** On `571656ff` or later, aim at the middle of a curve with an Observer and right-click, then place it nearby. Expect its marker to follow the selected position and direction on the curve. Put a solid block between your eyes and the rails and expect it to block selection. Restart and drive through the curve. Expect the observer to power only as the train passes. [Curve scenario](../tests/scenarios/create-train-observer-curve.txt)
- **[auto]** Try to bind a second Observer, Train Station or Train Signal to the same point. Expect the selection to be refused. Restart and repeat. Break the original observer, then expect the Train Signal to attach at that point.
- **[auto]** Carry iron ingots in a mounted chest. Put a Gold Ingot on the top filter slot and expect the lamp to go out. Replace the sample with an Iron Ingot and expect the lamp to light. Restart with the train docked and expect the sample and signal to return.
- **[review]** Drive clear of the selected rail. Expect the lamp to go out after a short pulse tail. Break the observer and expect the rail marker and filter preview to disappear. [Scenario](../tests/scenarios/create-train-observer.txt)

## Create mounted Fluid Tanks

- **[review]** On `6f122a03` or later, fill a two-block-tall Fluid Tank with one Water Bucket, glue one tank block to a train and assemble. Expect both blocks to leave the platform and the tank shell to travel with the train.
- **[auto]** Park on the watched rail. Select a Potion of Healing on the Observer and expect its lamp to go dark. Select a Water Bottle and expect the lamp to light. Restart with the train docked, then disassemble at that station. Expect the tank to stay connected and give back exactly one bucket of water.
- **[review]** Rotate a 2?2 tank a quarter-turn on an upward Mechanical Bearing and stop it. Expect its windows to face the new outer corners and the capacity and fluid amount to stay the same. Tip a two-block column sideways on a horizontal bearing and expect two separate tanks with the same combined fluid amount. [Bearing scenario](../tests/scenarios/create-bearing-mounted-tank.txt)

## Create mounted double chests

- **[auto]** The cargo changes landed in `8d41d8c1`. Put different items in the two halves of a double chest, glue one half to a train and assemble. Drive to another station, restart, then disassemble. Open the restored double chest and expect a 54-slot inventory with both items in their original halves.
- **[auto]** Use a Train Observer to watch the destination track. Filter for the item from the half without glue and expect the Observer to power while the train sits over its watched rail. [Train scenario](../tests/scenarios/create-train-double-chest.txt)
- **[review]** Watch a regular and a trapped double chest while the train travels or the bearing turns. Expect both halves to stay joined and the latch to face outward. Expect the moving model to disappear when the chest is placed back in the world.
- **[review]** Rotate a double chest horizontally with a bearing and expect it to land as a double chest facing the new direction. Tip a trapped double chest so one half lands above the other and expect two single chests with their original contents. [Bearing scenario](../tests/scenarios/create-bearing-double-chest.txt)

## Create Crafts & Additions 1.7.2 (issue #67)

- **[auto]** [Machine ambience](../tests/client/createaddition-machine-ambience.txt)
  passed 28 checks with the pinned audio. The companion played the alternator,
  accumulator and Tesla loops, including alternator playback after restart.

- **[auto]** [Item defaults](../tests/client/createaddition-item-defaults.txt):
  128/128 steps on both the retained cake-support and fresh `5b9e6cbd6` packages, eight inspected
  screenshots, release stack sizes and item names/textures, including a
  repeat stack split after restart.
- **[auto]** [Recipe acquisition](../tests/client/createaddition-recipe-advancements.txt):
  83/83 steps on both the retained and fresh packages (v5), all 25 unconditional recipe criteria
  through actual item pickup, initially locked recipes, pickup sound and
  inspected inventory. With opt-in player saves, the extended scenario
  passes 143/143 steps, including all 25 criteria after restart and
  the matching inspected inventory before/after restart.

- **[auto]** [Fluid bucket scenario](../tests/client/createaddition-fluid-buckets.txt)
  verifies two of each released bucket, separate one-item stacks, both held
  and inventory textures and zero render diagnostics (25/25 steps, all three
  screenshots inspected). [Server scenario](../tests/scenarios/ws4-createaddition-fluid-identities.txt)
  verifies fluid identity lookups, survival burner use, empty bucket returns
  and restart. Native seed oil world placement is covered by the 50-step
  [seed oil scenario](../tests/client/createaddition-seed-oil-world.txt).
  The candidate [bioethanol scenario](../tests/client/createaddition-bioethanol-world.txt)
  passes 50/50 steps including survival bucket use, exact flow levels,
  restart, recovery and resolved release textures. Three inspected frames
  show the translucent stepped levels and recovered bucket; continuous
  sloped surfaces remain #1907. Candidate requires the 410-state decision.

**[review]** Liquid burner: [real-client scenario](../tests/client/createaddition-liquid-burner.txt)
places inert, kindled and superheated burners, verifies the cage and projected
parts, observes normal/soul/smoke particles and repeats after restart. After
#1384 and #1487 all 46 steps pass with zero render diagnostics; the inspected
screenshots show textured cages and colored heads. Shared carrier shape gaps
(#1370) and viewer-local tracking remain open.

**[auto]** Liquid burner scrolling flame: compare the 24-quad full-bright
flame beneath a basin or fluid tank at fading, kindled and seething heat
with the original release. Observe changing UVs over client ticks, normal
versus soul textures, absence without a valid machine above, and restoration
after restart. [Real-client scenario](../tests/client/createaddition-burner-flame.txt)
passes 102/102 with the #1259 active-frame probe: seven positive observations
of exactly one submitted 24-quad mesh, release texture, full-bright packed
light and UV motion on the same UUID across client ticks; four observations
of zero meshes and carriers after deactivation/removal. Six inspected frames
show the colored burners and restoration after restart. Carrier floor gaps
and viewer-local head tracking remain separate issues.

- **[review]** Place and eat chocolate and honey cakes with full and depleted hunger. Check all seven bite models, three food points and 1.8 saturation gain, comparator output, candle conversion, no item drop, and support removal. Fill the baked bases with exactly 500 mB of chocolate or honey and compare spout visuals. Confirm biomass pellet block burns for 57,600 ticks. Headless fresh/restart food and fuel scenarios passed; native fluid sourcing and synchronous placement validation are still pending.
  [Cake model scenario](../tests/client/createaddition-cake-models.txt) passes 62/62 steps, including all fourteen textured bite models before and after restart. [Survival cake scenario](../tests/client/createaddition-cake-eating.txt) passes 78/78 steps: actual placement consumes the item, full hunger rejects a bite, both flavors restore three food points per bite (first bite 1.8 saturation), candle conversion consumes the candle, and both bitten cakes and candle cake survive restart. All four screenshots inspected; dark models before restart, floor occlusion and oversized selection outlines remain (#1472/#1370). Spout presentation remains open.
  [Cake support scenario](../tests/client/createaddition-cake-support.txt) passes 56/56 steps: unsupported placement retains the item, valid placement consumes it, both cakes persist across restart and disappear when their support is removed. The screenshot still shows dark textures and oversized outlines (#1472/#1370).
  [Cake spout scenario](../tests/client/createaddition-cake-spout.txt) passes 114/114 with the corrected reconnect camera and retained post-#1947 artifacts: survival depot insertion, rejection at 499 mB, both exact 500 mB conversions from 501 mB, two restarts and empty-hand recovery of both outputs. All four frames inspected; both copper bodies remain visible with a continuous floor throughout processing, but the nozzle/fluid animation (#1960) remains absent.
  [Biomass fuel scenario](../tests/client/createaddition-biomass-fuel.txt) passes 65/65 steps on fresh packages, including survival furnace/smoker menu insertion, fuel consumption, cooking and restart. All three screenshots inspected; the smoker flame is lit but the long-burning block leaves the furnace flame indicator grey (#1779). Functional acceptance only; indicator parity remains open.
- **[review]** Walk into dry and waterlogged barbed wire, compare the released horizontal/vertical slowdown, contact sound, damage and fall reset; check creative-flight behavior. The native falling-item comparison and moving-pig damage passed, but do not establish client prediction parity.

**[review]** Pending real-client acceptance with the companion and exact release assets: compare motor and alternator shaft direction, scroll control and powered animations; rolling mill item insertion/output and moving rollers; all connector orientations, relay modes, wire sag/preview and survival spool refunds; accumulator seams, capacity and comparator; electric pump placement, waterlogging and rotating partials; Tesla light, discharge and charging. Repeat after restart and on moving contraptions where supported. Full-package headless regression scenarios now pass after #192; they do not verify rendering.

**[review]** Rolling mill rollers: place mills on both horizontal axes, drive them at
64 RPM, reverse the drives, stop and restart. Check that the second shaft is
four pixels above the first and turns in the opposite direction, without
duplicate or lingering geometry after restart or removal. The fresh/restart
scenario verifies display count, offset, orientation and powered motion;
actual smooth rotation, light and processing particles remain client checks.

[Real-client rotation scenario](../tests/client/createaddition-rotating-machinery.txt)
passes 44/44 steps, including both mill axes, rendered rotation changes and
restart. Screenshot inspection shows dark machine silhouettes and floor gaps
despite zero render diagnostics; exact geometry, texture and lighting remain
open. See the release ledger for the artifact identities and report.

**[review]** Wire spool sound packets now pass the bot scenario for link, duplicate
rejection, unlink and empty remover; compare xylophone pitch 1.0/0.5 and
didgeridoo at volume 0.7 against the release, including the original
client-local audience versus the server's nearby-player delivery.

**[review]** Wire wrench: automated fresh/restart checks verify mode cycle, bone-block hit
sound, raw copper-wire refund, relay pickup with no creative refund, and both
connector and relay empty-spool exchanges after the #614 host fix. Check
actual connector mode textures, wire removal visuals, inventory updates and
pickup sounds in the companion client.
The [wire wrench and shears client scenario](../tests/client/createaddition-wire-wrench.txt)
passes 84/84 steps on both retained and freshly built packages: real survival mode cycling, exact
model IDs, restart with the selected mode and link, both shears sounds,
four raw copper wires and removal of the link display without breaking the
connector. Four inspected screenshots show dark connector bodies, floating
endpoints and floor gaps (#1472/#1370); mode texture parity is still open.
Sneak-wrench pickup and spool exchange remain covered by the native fixture.

**[auto]** Redstone relay: input/output tip selection, powered and
unpowered models and visual wire attachment against 1.7.2. The horizontal
north-facing relay passes a native scenario with wrong-side power rejected,
5000 FE transferred on correct-side power, and both power and links restored
through restart. The wall-mounted fixture likewise verifies top/bottom power
and horizontal power rejection. The horizontal relay's frozen waits,
two-tick transitions, short-pulse latch and pending-transition restart
also match the original Java server.
[Horizontal scenario](../tests/scenarios/ws4-createaddition-relay.txt);
[wall scenario](../tests/scenarios/ws4-createaddition-relay-wall.txt).
The [relay real-client scenario](../tests/client/createaddition-relay.txt)
passes 128/128 steps on the tracked-wire candidate: both actual spool tip selections, no early energy
buffering, wrong-side rejection, exact 5000 FE delivery on correct-side
power, powered/unpowered model IDs and restart. The [wall-mounted client fixture](../tests/client/createaddition-wall-relay.txt)
passes 138/138 steps: both actual spool tip selections, horizontal power
rejection, top/bottom power, exact 5000 FE transfer, and model/link/energy
persistence. Both scenarios assert the exact separate port mesh keys,
48 quads, anchor positions, origin, restart persistence and selective
cleanup; completed-frame vertices confirm the released tip coordinates.
The inspected restart frames show the attached wires and daylight,
including the powered wall relay's shadow. The tracked-wire receiver and
consumer are merged (#2846, #2848); the prior support-face fixture is on
main (#2733).

**[auto]** Stationary wire rendering (#2848, #2846):
[copper link](../tests/client/createaddition-wire-link.txt) 60/60,
[gold/electrum variants](../tests/client/createaddition-wire-variants.txt) 104/104,
[wrench/shears](../tests/client/createaddition-wire-wrench.txt) 89/89 and
[held/placed festive wire](../tests/client/createaddition-held-wire.txt) 95/95,
[horizontal relay](../tests/client/createaddition-relay.txt) 128/128 and
[wall relay](../tests/client/createaddition-wall-relay.txt) 138/138, and
[vertical and rising diagonal links](../tests/client/createaddition-wire-vertical-slope.txt) 85/85.
The integrated 26.3 client verifies the release's 48 strip quads per wire,
attachment anchors, ordinary daylight and live block-light gradient,
seven full-bright RGB bulbs, actual survival input, restart, selective
removal and private preview cleanup. The vertical and diagonal fixture
also verifies the two crossed strips at steep angles and rising sag,
with both submitted vertex arrays unchanged across restart and selective
festive lamp removal. Inspected frames show the copper,
gold and electrum strips joining the actual connector tips and the seven
festive bulbs after restart, without render errors. See the [release
ledger](https://github.com/devmogged/moddedMC-rust/blob/775113bd1f91d048b1f580647cab7483f46c5588/docs/ws/createaddition-1.7.2.md) for exact artifacts and reports.
This evidence is against the tested integration; both PRs are now merged.
The [contraption wire scenario](../tests/client/createaddition-wire-contraption.txt)
passes 56/56 steps with real spool input, quarter-turn settlement and
restart. Four inspected frames show the wire before and after movement,
but the mounted connector and wire geometry is absent and settled
connectors remain dark or occluded. Actual moving geometry and attachment
parity remain open.
  [Held-spool preview](../tests/client/createaddition-held-wire.txt) uses
  viewer-only textured meshes rather than dust. The client scenario passes
  58/58 steps including actual festive spool selection, deselection,
  reselection, linking, refund and world restart; all five screenshots were
  inspected. The two-player server fixture verifies private delivery, clearing
  and saved selected-spool metadata after restart. The [selected-spool
  persistence scenario](../tests/client/createaddition-selected-spool-persistence.txt)
  passes 69/69 with player saves enabled: selection metadata and preview
  survive restart, deselection clears the preview, and the original spool
  completes the link with exactly one empty spool returned. Four frames inspected.
  The newer 95-step festive fixture above verifies the private mesh and
  placed-wire lighting; moving and unloaded-end geometry are distinct checks.

**[auto]** [Ponder storyboards](../tests/client/ponder-createaddition-all.txt):
462/462 steps on integrated and standalone Additions packages (#2837),
24 captures each. All 13 additional unconditional tutorials opened and
displayed localized titles/captions; no render errors. The ComputerCraft
tutorial is conditional. This baseline checks scene playback, not exact
block-entity animation.

**[auto]** [Ponder connector phases](../tests/client/ponder-createaddition-wires.txt)
pass 86/86 on the refreshed integration, with seven completed frames and
eight source-verified link meshes; the Ponder wire fix is merged (#2897).
[Animation phases](../tests/client/ponder-createaddition-animations.txt)
pass 220/220 on #2934 head `ab24404c74`, with 14 completed frames and
14 captures. The independent checker verifies the submitted poses against
the release formulas for pump collars, servo levers and rotation, bearing
shafts and portable interface extension. The earlier full integration
`70c30e7608` passed 1,467/1,467 steps across all ten fixtures, including
all ten render-diagnostic assertions and all 53 placed-world mesh
observations. Exact artifact/report hashes and the resolved wait-deadline
failure are recorded in the [release ledger](https://github.com/devmogged/moddedMC-rust/blob/775113bd1f91d048b1f580647cab7483f46c5588/docs/ws/createaddition-1.7.2.md).
After the recipe-book and testkit platform changes, integration `730f37a269`
plus test-only `122a4d7dbf` passed a fresh 853/853 steps: 220 animations,
86 connector phases, 85 placed vertical/diagonal wire and 462 full playback.
All four render-diagnostic assertions passed; the seven completed Ponder wire
and 14 placed mesh observations reproduce the earlier reports exactly. Both
native wire scenarios passed. Long waits in the remaining Ponder fixtures
now use explicit deadlines, without changing their tick counts or assertions.
The animation PR #2934 is merged (`37dd4341a1`). On frozen merged main
`fdd0328d4c`, engine `003d4c3d8f`, the complete suite passed **1,467/1,467**
steps: all seven placed-wire fixtures (699), Ponder animations (220),
connector phases (86), and full playback (462). All ten render diagnostics
passed; all 53 complete world-mesh observations and seven completed Ponder
wire frame observations exactly reproduce the source-verified reports.
The independent pose checker passes 14 frames and 63 parts. Both native
wire fixtures passed uncached. Inspected copper, gold, electrum, festive,
shearing, relay, vertical/diagonal, and Ponder frames confirm their
respective visible results. Exact merged-main artifact/report hashes are
recorded in the [release ledger](https://github.com/devmogged/moddedMC-rust/blob/775113bd1f91d048b1f580647cab7483f46c5588/docs/ws/createaddition-1.7.2.md#merged-main-acceptance--2026-12-10).
This completes the placed-wire and Ponder acceptance in #67; moving
contraption geometry (#1575) and optional integrations (#2751) are separate.

**[review]** Cross-owner energy: link an Additions pull/push graph through a New Age
copper wire to a separate Additions graph feeding a Tesla. Compare connector
mode textures and wire attachment on both networks, including after restart.
The bot checks exact delivery of 5000 FE and empty source/buffers; it does
not establish the graphical presentation.

**[review]** Tesla audio: hear one loud zap per pulse with an exposed living target and
occasional little zaps during sustained power; compare volume and the released
audio assets. The bot verified both event packets and restart; audible playback
and continuous client ambience remain pending.
The [discharge client scenario](../tests/client/createaddition-tesla-discharge.txt)
passes 79/79 steps with the fresh-placement lifecycle fix: both 1000 FE
pulses, protected and exposed mob health, restart, both loud zaps and the
little zap, powered/off model identities and zero render diagnostics. All
three screenshots inspected; the body and powered head remain dark and the
outline is oversized (#1472/#1370). Sound-event receipt establishes client
delivery, but exact audible volume and visual parity remain open.

**[review]** Tesla and electrum amulet item FE: charge Refined Storage wireless grid and
monitor stacks, observe their energy tooltips and the Tesla powered animation,
then hold an amulet opposite a partly charged battery. Compare the charging
sound, particles and Shocking effect to the release; creative batteries must
remain unchanged. Headless fresh/restart checks verify exact energy and stack
component preservation, not the graphical or audible presentation.
The [capacitor depot client scenario](../tests/client/createaddition-tesla-capacitor.txt)
passes 74/74 steps: survival placement, 1500 FE partial charge and restart,
5000 FE full charge with exactly 500 FE remaining in the coil, actual pickup,
preserved marker and both coil model identities. Both screenshots inspected;
the active head and body are dark (#1472). Belt-side presentation and
foreign-item charging still need client acceptance.

**[auto]** [Capacitor charge gauge](../tests/client/createaddition-capacitor-gauge.txt):
104/104 real-client steps passed, including empty, partial and full tooltips
and 0/4/13-pixel bars, native depot charging, reconnect, three guarded 500 FE
extractions, preserved custom name/lore and marker, vanilla pickaxe and backtank
bars, and zero render diagnostics. Three inspected screenshots show the cyan
bars appearing, persisting and disappearing on discharge. Non-default server
configuration is covered by host/companion tests; the integrated configured
client fixture remains dependent on #1991.

**[review]** Tesla sequenced assembly: load the test-only charging assembly datapack and
compare the intermediate item progress tooltip, coil powered animation,
charging feedback and final result against a matching Java installation.
Headless tests establish both stages, FE debit and restart behavior; actual
client tooltips, JEI/recipe presentation and audio are still pending.

**[auto]** [Handheld diamond grit sandpaper](../tests/client/createaddition-sandpaper.txt):
60/60 real-client steps passed: interrupted use returns the unpolished item
without wear, completed use advances damage 1022 to 1023, and the final use
after reconnect breaks the sandpaper and leaves exactly two polished quartz.
Three inspected screenshots show both held textures, the first polished item,
and the empty hand after breakage. No render diagnostics.

**[review]** Compare the active handheld and deployer polishing animations;
biomass storage block appearance and furnace duration; barbed wire
horizontal/vertical and wet/dry placement, contact damage and movement
multipliers. These presentation and contact checks remain pending.

**[review]** Material parity: compare wet/dry barbed-wire mining and correct-tool drops,
portable interface and liquid burner mining/sounds, and filled-map colors
for electrum (terracotta yellow), biomass (green) and burner (gray).
Fresh/restart headless checks verify hardness, blast resistance and
wrong-tool/no-drop versus pickaxe/one-drop behavior; actual map presentation
and mining feedback remain client checks.

**[review]** Accumulator layer placement: extend a formed 2x2 accumulator upwards and
downwards, including insufficient items, obstruction and player collision.
Compare connected textures, goggles and the release's quieter extra placement
sounds; native fresh/restart tests verify four-item debit and FE conservation.

**[passed]** Stationary accumulator goggles: [client scenario](../tests/client/createaddition-accumulator-goggles.txt) passed 63/63 steps on the released assets and shared goggles service. Controller and member show the same live stored FE and capacity, including a changed balance, reconnect and split. Each of the three split survivors holds exactly 2,000,000 FE with the matching capacity. Unequipped viewers see no tooltip. Three screenshots inspected; dark block carriers remain tracked separately (#1472). Configured and moving-contraption readouts remain to be checked.

**[passed]** Electrical machine goggles: [client scenario](../tests/client/createaddition-power-goggles.txt) passed 69/69 steps, including signed motor settings, redstone inhibition, signed alternator speed, pump minimum and zero consumption, unpowered/powered servo and signed servo settings, restart and unequipped absence. Five screenshots confirm the live HUD; the motor and alternator body rendering remains open (#1992), and exact outlines remain #1370. Configured non-default rates and moving-contraption readouts remain unchecked.

**[passed]** Tesla recipe goggles: [client scenario](../tests/client/createaddition-tesla-goggles.txt) passed 52/52 steps: actual survival book insertion, absent idle tooltip, stalled infinity, active 2m estimate, exhausted infinity, 36,000 FE debit, reset transient progress on restart and unequipped absence. Three inspected frames show the textured coil and expected HUD, including powered spark geometry. Exact selection shape and full animation parity remain open.

**[passed]** Stationary connector goggles: [client scenario](../tests/client/createaddition-connector-goggles.txt) passed 71/71 on compatible retained artifacts, including all three connector types, four modes, live 1 FE/t and zero usage, restart, source removal and unequipped absence. Four inspected frames confirm the live rows; cube outlines and detached wire tips remain #1370. Integrated current-main acceptance remains open.

**[passed]** Relay goggles: [client scenario](../tests/client/createaddition-relay-goggles.txt) passed 73/73 on the #1996 hit-location host and again on the freshly built integrated #2044 artifacts. Both floor and wall banks select the correct network, including actual survival links, separate 1 and 0 FE/t readings, restart, source removal and unequipped absence. All three refresh screenshots inspected: correct localized HUD rows and textured relay; exact selection outlines and wire endpoints still need their separate fixes. Exact artifacts and report are recorded in the release ledger.

**[passed]** Rolling input particles: [client scenario](../tests/client/createaddition-rolling-particles.txt) passed 51/51 on the full-stack particle host, including real hopper insertion, both signed drives, matching native and vanilla input model/count/name/sprite, restart and exact 14 electrum rods and six copper rods. Two inspected frames show the native yellow fragments before and after restart. Static mill body and shaft lighting remain open; this does not establish complete machinery animation parity.

**[review]** Network and storage configuration: use the fixtures under
`tests/fixtures/createaddition-{wire,accumulator,pei}-config`. Link the
20-block small and 40-block large wire pairs, check the powered light, and
restart. Verify the configured accumulator capacity and formation limits in
goggles and on a moving contraption, and compare docked interface animation
at the configured rate. Automated scenarios verify the server's links,
capacity, FE conservation and restart. Loaded-air support loss, exact raw-wire
drops and default connector support-ignore pass fresh/restart scenarios.
Visual feedback and exact center-support shape handling remain unchecked or
incomplete (#389).

**[review]** Servo: place it facing each axis, use a wrench to rotate its facing and roll,
and compare the four side settings and the rear RPM control to the release.
Power it with FE and apply unequal redstone strengths to opposite limit faces;
expect the difference to set a signed angle and the body to place at the
selected limit or on return according to movement mode. Assemble a nonaxial
body empty-handed, restart while assembled, and disassemble it empty-handed.
Check the body and disc move together, including negative facings, and compare
sound, animations and collisions. Redstone-driven axial assembly/placement and
manual assembly/restart/placement passed with the full packages; client checks
and the remaining controls are pending.
[Real-client scenario](../tests/client/createaddition-servo.txt) passed 88/88:
both signed redstone limits, actual empty-hand capture of a nonaxial body,
reconnect with the captured blocks absent from stationary world data, and
actual empty-hand disassembly. Five inspected frames show the textured
servo, rotated axial structure and visible nonaxial body before and after
restart and settlement. Other axes, exact disc animation, collision, sound
and the released settings board remain open.

**[passed]** Digital adapter block lifecycle: [real-client scenario](../tests/client/createaddition-digital-adapter.txt)
passed 54/54 with real survival placement, one-item debit, the released model
and icon, reconnect/restart, sustained diamond pickaxe mining and recovery of
exactly one item. All three screenshots inspected; no render diagnostics.
This proves recovery, not exact mining duration or the optional peripheral.

**[passed]** Digital adapter Display Link: [real-client scenario](../tests/client/createaddition-digital-display.txt)
passed 81/81, including survival target binding, one-item placement debit,
actual dialog selection of line 2, all three subsequent sign lines cleared,
first line preserved, restart, and a fresh edit cleared by the restored link.
All four screenshots inspected; the correct selection and visible sign text
agree with the assertions. The shared Display Link still uses a generic dialog
rather than the released Create screen (#71). Optional ComputerCraft interactions
require the ComputerCraft provider.

**[passed]** Accumulator sign Display Link: [real-client scenario](../tests/client/createaddition-accumulator-display.txt)
passed 188/188, with actual survival link placement on a non-controller member,
one-item debit and menu selection of all five modes. The exact percentage,
stored/capacity/remaining SI text and ten-glyph bar appear on the sign; its
other line is preserved. After restart the restored mode changes from two to
five filled glyphs as stored energy increases. All seven captures inspected;
the generic dialog has clipped labels and is tracked by #71.

**[review]** Accumulator powered Display Board: the headless scenario verifies
numeric and wide pixel cycles, saved FE label and three-glyph full bar after
restart. The actual label editor, glyphs, width and flap animations still
need complete graphical acceptance.

**[review]** Mechanical crafting: arrange the released alternator, motor, pump and Tesla
recipes in sparse crafter grids, insert ingredients in survival and power the
grid. Check arrow orientation, merging item animations and final output.
The native scenario verifies every ingredient before and after restart and
exactly one persistent output for each recipe.

**[review]** Liquid blaze burner: apply a straw to a regular blaze burner, preserving its
facing. Feed coal and a lava bucket in survival; compare the heat-dependent
model, light, comparator, goggles, sound and particle feedback to the release.
Restart with fuel left and break the burner for the original burner and straw.
The full-package bot verified conversion, consumption, bucket return, saved
fuel and loot. The itemless registration regression verifies absent direct
item identity, the ordinary burner alias, straw consumption and released loot
across restart. Actual creative pick-block is scripted in
[createaddition-burner-itemless](../tests/client/createaddition-burner-itemless.txt);
passed all 35 steps, including Creative mode and exact one ordinary burner
before and after restart. Both inspected screenshots show the named burner
in the hotbar. The cage still needs visual parity (#1173, #1254, #1260).
The full-package heat scenario also verified heated/superheated mixing and
boiler heat across restart and removal. The pipe scenario verified
bidirectional transfer, default 1000 mB capacity, restart and pumped lava
burning. For the non-default settings, set
`liquid_blaze_burner_max_liquid_capacity = 2500` and
`liquid_blaze_burner_max_heat_capacity = 4000`, then verify that a second lava
bucket is accepted when at least 1000 mB remains free and that a partial bucket
is never inserted. Restart with fluid and fuel remaining and check both values.
Check pipe fittings, fluid rendering and visual heat feedback on a real client.
The [burner goggles scenario](../tests/client/createaddition-burner-goggles.txt)
passed 43/43: empty capacity, controlled water/ordinary fuel NBT, live tank
and burn-time updates, expiry, reconnect and unequipped absence. Three
inspected frames show the colored readout, including after restart. It does
not establish actual fuel insertion or configured/creative readout parity;
dark carriers and floor gaps remain on the tested pre-#1947 artifacts.
The independent native ABI fixture verified the same tank on all six
faces, read-only simulation, capacity clipping, mixed-fluid rejection and
restart persistence. Real adjacent-mod integration with Backpacks is
pending #1010; verify transfer and tank/heat feedback in the actual client.
[Scenario](../tests/scenarios/ws4-createaddition-shared-fluid-handler.txt)
The bot now also verifies the bucket-empty, blaze-shoot and heat-transition
blaze-ambient packets for solid and liquid refueling, creative cake feedback
and persistent seething. Compare volume, pitch, particles and local crackle
against 1.7.2 with the real client.
Apply the same Engineer's Goggles to two burners and restart; verify both
decorated blaze heads, remove one with an empty hand and confirm the other
remains decorated after restart. The bot verified the independent saved
flags, nonconsumption and no removal drop; actual visuals remain unverified.
[Scenario](../tests/scenarios/ws4-createaddition-liquid-goggles.txt)
The stationary head, liquid hat and small/normal goggles now have released
model parts. Compare their facing, pivot, scale, heat variant and alignment
with the actual 1.7.2 client, including basin and fluid tank above the burner.
The bot verified exact part identities, two independent burners, no duplicate
displays after restart, and complete cleanup. The generated pack contains all
eight head/hat/goggles models and required textures. The normal and
superheated small/large rod models now animate with the released bobbing
offsets, and the bot verified position changes, heat transitions, removal and
restart; compare brightness, UVs and interpolation on the actual client.
The head, hat and goggles now share the released bobbing offsets; the bot
measured both sides of the inert head's motion. Check actual head tracking,
angle interpolation and bobbing against 1.7.2. Ambient smoke, flame/soul
flame and refuel burst positions/motion are implemented as bounded server
packets and unit-tested; actual receipt and rendering remain unverified
(#923). Scrolling flame mesh and original OBJ cage remain incomplete.
[Scenario](../tests/scenarios/ws4-createaddition-liquid-burner-visuals.txt)

**[review]** Portable energy interface: place opposed interfaces on a powered servo body
and a stationary energy network, one block apart. Compare extension, docking,
rotation stall, redstone disconnect and retraction to the release. Check both
directions of FE transfer, then restart and disassemble without changing total
stored energy. Rendering and other contraption types remain pending.

**[review]** Shocking: discharge a Tesla at a player and an unarmored mob; both should be
immobilized briefly, while full chainmail prevents the effect. Hold an amulet
opposite a partially charged capacitor and check the longer immobilization on
charging. Compare particles, effect icon and input feedback against the release;
native speed and expiry have passed the bot scenario.
  The [real-client scenario](../tests/client/createaddition-shocking.txt)
  passed 101/101 steps, including player and mob immobilization, chainmail
  immunity, expiry and movement restoration, actual zap sounds, capacitor
  charging, tooltip/bar and charge/marker persistence across restart. Five
  screenshots were inspected. Tesla/status-icon visual parity and player
  input feedback remain under review; native effect icon projection is tracked
  by #2082.

**[review]** Stationary wrench: rotate a motor and alternator around each clicked axis,
reverse a wet and dry electric pump, and verify the correct shaft/pipe model,
sound, live pressure direction, and survival sneak pickup. The bot verified
dry rotation, signed motor speed, pump RPM, restart and item counts. A separate
wet pump bot scenario also verified live 1250 mB transfers in both directions
with restart persistence; visual and sound fidelity still need client checks.

**[review]** Additional stationary wrench: bot checks cover portable interface, Tesla,
rolling mill, barbed wire and liquid burner orientation plus accumulator and
digital adapter no-op and survival pickup. Compare the source wrench sounds,
rendered rotations and liquid burner loot in a real client.

**[review]** Motor/pump value boxes: compare the motor rear-face and pump perpendicular-face
controls against the released settings board. Stock-client left/right clicks
and sneak coarse adjustment pass the bot scenario; original scroll interaction,
value-box appearance and feedback sounds remain client checks.

**[review]** Liquid burner arm point: select a depot and a liquid burner with the Mechanical
Arm item. Check the deposit-only point highlight, claw motion and fuel sounds.
Offer creative blaze cake (untouched), coal near the burn capacity (one accepted
without overflowing), then a lava bucket (empty bucket in the claw). With a
datapack supplying the legacy special fuel tag, offer a tagged blaze cake and
check the seething transition. Compare with Additions 1.7.2, restart, and inspect
the retained items and liquid level. [Scenario](../tests/scenarios/ws4-createaddition-arm-burner.txt)

## Create Enchantment Industry 2.5.4 (issue #69; pending)

- **[auto]** The [machine lighting check](../tests/client/cei-overflow-lighting.txt) passed all 47 steps with Create, New Age and Enchantment Industry together on 26.3. It checks static machine bodies on the render path assigned by this pack.

- **[review]** Strike a Create experience block directly, then one supporting a vertical or horizontal lightning rod. Verify the super-experience block's appearance, natural thunder and the released random-walk conversion sparks. Headless direct/rod charging and restart passed; the exact client level-event particle distribution remains unverified. [Scenario](../tests/scenarios/cei-lightning-charge.txt).
- **[review]** All five unconditional recipes passed in the actual crafting table, with exact output names/counts and ingredient depletion, including a repeat after restart ([client scenario](../tests/client/cei-ordinary-crafting.txt), 224/224). The graphical harness disables player persistence; the [headless crafting scenario](../tests/scenarios/cei-ordinary-crafting.txt) verifies saved outputs. Recipe book presentation remains unchecked; XP-block inventory models showed brown fallback cubes. Use the super-XP block and nugget as Attribute Filter samples, build a level-one beacon on nine super-XP blocks and blow a 64 RPM fan through each Blaze machine; filter selection, beacon level, smoking counts and persistence passed headlessly, but the actual filter UI and airflow need graphical checks. [Tags](../tests/scenarios/cei-release-tags.txt).
- **[review]** Experience hatch: attach to a Create fluid tank, deposit 15 XP with a ten-point cap, restart, sneak-withdraw ten and then the remainder with unlimited count. Bot verified exact XP/fluid conservation across two restarts. Check horizontal placement, waterlogging, appearance, wrenching, scroll/filter controls and other fluid endpoints in the official client; the latter mechanics are not yet fully implemented.
- **[review]** Experience hatch unsided endpoints: repeat the empty-hand deposit and sneak-withdraw on a spout and a grindstone drain, including the drain's normally inaccessible shaft side; on an ordinary item drain, confirm deposit refuses and withdrawal succeeds. Bot verified exact amounts and restart. Check appearance and interaction feedback in the official client.
- **[review]** Experience hatch basin: attach to basin containing ordinary XP in output and input and water in another input. Deposit into input and sneak-withdraw XP across both groups without touching water; verify client fluid visuals and feedback. Bot verified conservation and both restarts.
- **[review]** Experience hatch settings: click the low filter plate with three experience bottles; expect the ghost sample without consuming a bottle. Try a water bucket; expect rejection without changing the filter. Empty-hand click the plate, select the 10–100 XP range and then 10 XP; deposit 15 points through the upper opening and expect five left. Restart, confirm the saved sample and cap, clear the filter and select All XP, then sneak-withdraw through the opening. Bot verified the dialog actions, replay rejection, exact counts and restart. Check the plate hit area, actual ghost rendering and dialog usability with the companion client; the original hold/scroll board and super-experience filter remain pending. [Scenario](../tests/scenarios/cei-hatch-controls.txt)
- **[review]** Experience Lantern: stationary player XP transfer, rear-only piping, water rejection and restart pass [headlessly](../tests/scenarios/cei-experience-lantern.txt). Native orb attraction, full collection and partial stacked collection conserve XP across restart ([headless](../tests/scenarios/cei-lantern-orbs.txt), [actual client](../tests/client/cei-lantern-orbs.txt), 55/55). Both client renderer assertions and three terrain-ready screenshots passed; the remaining orb is visible above the green lantern before/after restart and the survival HUD shows level 2 after pickup. The first frame still shows the adjacent floor gap tracked in #1472. Six-face appearance, outline, actual light propagation, fluid rendering and wrench rotation remain to be checked.
- **[review]** With the exact release assets loaded, place a mechanical grindstone on each axis. Apply a second grindstone to an empty Create Item Drain from each horizontal direction. Expect the released drain model facing opposite the player, one grindstone consumed in survival, and the shaft connection only on its facing side. Power it, restart, and check the model and orientation again. Break the drain with a pickaxe and check that it drops the grindstone and Item Drain. The bot verifies conversion, consumption and kinetic persistence; rendering, loot and processing interactions need further checks.
- **[review]** Assemble aligned, independently powered counter-rotating grindstones and drop the four XP materials into the gap. Check visible item handling, fluid level/animation, sound and effects; stop or reverse one shaft, restart, and check stored input. Bot verifies exact material yields, rotation gating, restart and input recovery; rendering and fluid output remain pending.
- **[review]** With a stored item in the drain and the wheel above it, click the wheel empty-handed while stopped and while running at 64 RPM. Check that the item appears in the clicking hand, the powered survival pickup causes two damage, and creative pickup does not hurt. Repeat after restart and click again with an empty drain. Bot verifies survival retrieval, restart, exact damage and no duplicate; client visuals, creative and offhand interactions remain pending.
- **[review]** Hold rose quartz at a mechanical grindstone. Check no polishing while sneaking or below 30 RPM; at 30 RPM in either direction, one ingredient becomes polished quartz, with a 10-tick cooldown, short sanding sound and item particles. Repeat with a stack, one item, creative and offhand. Bot verifies the speed/sneak gates, counts, restart and sound event; check cooldown timing, rendered particles and audible resource assets with a real client.
- **[review]** Grind an enchanted sword and enchanted book in hand, then process a book in the drain. Check the remaining curse/glint, unchanged damage and custom name, XP feedback, input/output animation and ejection direction. Bot verified the supported single-item transformation, exact one-XP examples, one mB output, retained custom data and restart; direct mending-aware XP, two-hand repair and visual effects remain pending.
- **[review]** Feed three experience nuggets from a powered belt into a stopped grindstone drain. Expect one held in the drain and the other two on the belt; restart and power counter-rotating grindstones, then expect exactly 9 mB of experience and an empty drain. Bot verifies counts and restart. Check belt item rendering and visible intake; repeat with a funnel.

## Chunky 1.5.120 (#160)

- **[auto]** [Chunky across worlds](../tests/client/chunky-all-worlds.txt) checks operator access, error logging and the host radius limit through 26.3 chat. A wildcard start at the limit reports all three dimensions, keeps the Nether selected and allows pause and confirmed cancellation.

- **[auto]** [Chunky client progress](../tests/client/chunky-progress.txt) drives the 26.3 command input and checks non-operator denial, chat progress, silence, pause, restart, continue, cancellation and completion. Ten screenshots capture the datapack and Overworld progress bars, removal and restoration on permission changes and silence, and removal on pause, cancellation and completion. Inspect the captured HUD for text, color and progress; the scenario does not have a structured boss-bar assertion.

## Polymorph 1.1.0+1.21.1 (#63)

- **[auto]** [Polymorph recipe button](../tests/client/polymorph-recipe-button.txt) drives the companion button in the 2×2 grid, crafting table, Crafter, smithing table and three furnace types. It checks the result-slot placement with the recipe book open, recipe IDs for visually identical outputs, selection, and Escape.
- **[auto]** [JEI server recipes](../tests/client/jei-server-recipes.txt) requires Farmer's Delight and Polymorph. Add the three client dependencies listed at the top of the fixture through `MODDEDMC_TESTKIT_EXTRA_MODS`. The test opens the real viewer with R and clicks transfer. It checks rice and tomato counts, the exact recipe selected for two identical echo shards, a knowledge book unlock and topping up an active furnace without resetting its progress. Other adapters and stations remain in #2697.

- **[auto]** With those same JEI dependencies, use [Simple Storage Network](../tests/client/storagenetwork-jei.txt) and [Refined Storage](../tests/client/refinedstorage/jei-transfer.txt) to transfer a conflicting recipe and a shaped recipe with a tag. The table spends the player's items first. The Crafting Grid prefers the most abundant alternative, leaves named ingredients alone and refuses to overwrite a full matrix. The Pattern Grid records missing ingredients without withdrawing them.

- **[review]** CEI hopper/dropper input: test a stopped drain with a side hopper containing three XP nuggets and a hopper below; verify one held, two retained, restart, counter-rotate, verify 9 mB, then test a refused bottom dropper and successful side dropper (12 mB total). Bot verified inventory and fluid persistence; compare the original machine item rendering and feedback in the official client.
- **[review]** CEI drain direct output: block both exits with occupied depots, polish one quartz, restart, clear the output-side depot with empty hand, confirm one polished quartz transfers without an item entity, then restart again. Bot verified this and free-air regressions; compare moving-item rendering, funnel/belt transfers and sound with the release in the official client.
- **[review]** CEI automated drain polishing: bot verified full XP tank, counter-rotation, saved input/output across two restarts and exactly one free-air output. Real-client processing animation, sound, item rendering and advancement still require checking.

## Lootr 1.26.43.126 (#36)

- **[auto]** With the current Fabric jar staged by `scripts/pack-lootr.ps1`, the [Java 26.3 presentation check](../tests/client/lootr-presentation.txt) covers the named chest, sideways shulker, decorated pot, barrel and floor-mounted item frame. The frame retains its reference after a claim. A second hit grants no extra item. The [two-player frame scenario](../tests/scenarios/lootr-create-frame.txt) also checks that a second player can still loot it after restart.

- **[review]** Place a Lootr pot with four different sherds and a sideways shulker. Check the pattern on each face, the pot's wobble when interacted with, and the shulker's ten-tick open and close animation, direction, sound and entity displacement. Look from a second nearby client while the first opens each container.
- **[review]** Open a chest as Alice while Bob watches it. Check that Alice sees the claimed marker and Bob sees the available marker. Sneak-use to clear Alice's marker, then refresh the chest and repeat with both players on the same configured loot team. Verify marker state after chunk unload and reconnect.
- **[review]** Brush with each hand and each configured main arm. Check that the dust stage and revealed item disappear for the brusher when progress decays or the claim completes, and never appear for the bystander. Check **Containers and entities looted** in General Statistics. Test toast, overlay and disabled feedback with different `lootr-client.properties` files on two clients.

- **[review]** Generate a new End ship with the default configuration, then generate another with `convert_elytras_to_item_frames=false` and `convert_elytras_to_chests=true`. Have two players loot the same frame or chest. Both should receive an Elytra and only the player who claimed the frame should see its item disappear. Repeat with `item_frames_self_support` on and off after removing the backing block.
- **[review]** Open a moving chest cart with a tick-managed refresh or decay. Verify the expired screen closes, then confirm refresh restores loot on reopen and replacement decay leaves an empty vanilla cart. With private break drops enabled, confirm a protected hit drops only the attacker's private inventory once and a permitted hit settles the cart.
- **[review]** Complete the hundredth claim with an empty inventory slot and again on a fixture with a full inventory. Confirm the release advancement appears and one trophy is delivered to the available slot or dropped as overflow. After a restart, the completion and trophy receipt should still be recorded.

- **[review]** With the conversion-provider-disabled fixture installed, assign loot to a vanilla chest and confirm it retains its vanilla appearance and seed after restart. With the conversion-provider-priority fixture, the same chest should convert to the Lootr trapped variant, preserve facing, and retain each player's private claim after restart. Compare block and menu appearance with the release. Both overrides and the default provider pass protocol scenarios.

- **[review]** In each `break_mode` (`default`, `always`, `never`), try ordinary and sneaking destruction of a loot-table chest and reference barrel in survival and creative; check that denied attempts preserve the block and private inventories, that the client corrects its block state, and that the warnings appear. Unconfigured containers should remain breakable. Compare mining animation, message style and localization with the release; [private block drops](../tests/scenarios/lootr-private-break-drops.txt) and [cart drops](../tests/scenarios/lootr-cart-break-settlement.txt) have separate protocol coverage.
- **[review]** Install the `lootr-break-tags` fixture datapack and attempt to break loot-table chests, barrels and trapped chests without sneaking. The enabled chest and barrel removed from the nested prevention tag should break; the trapped chest should remain and warn. The protocol scenario passes before and after restart; verify actual client block corrections and animations.

- **[review]** In a disposable world, verify the seven variants retain their respective mining sounds and hardness under `blast_resistance=none`, `resistant` and `immune`. Confirm the visible destruction/survival of the blocks matches the protocol scenarios (63 block assertions across all three modes and restart). This does not validate private-inventory drops.

- **[review]** With default configuration and then `power_comparators=false`, place each supported Lootr chest or barrel against a comparator. Confirm strength one or zero respectively and observe the comparator lamp and dust after reopening and restarting. Protocol scenarios verify the seven output values with a neighbor update; visual feedback remains unchecked.

- **[auto]** As an operator, run `/lootr cclear <player>` while that player holds a stack on the cursor in a private chest. Confirm the old screen closes, the cursor stack returns once, and reopening both cleared chests yields fresh claims while another player's stored inventory remains unchanged. The two-shard protocol scenario verifies cursor return and restart; inspect actual screen closure and cursor correction in the official client.

- **[review]** Repeat the private chest slot throw and outside-window cursor throw using two survival clients and two separately marked items. Verify the actual stack names, cursor correction, dropped item model, pickup and empty private view of the second player. The Lootr-specific protocol regression covers both injected crash boundaries and exact counts/components across a second player's pickup and restart; graphical behavior still needs an official client.

- **[auto]** [Three simultaneous claims and a private cart](../tests/client/lootr-multiplayer-claims.txt) use a real Java 26.3 client and two headless peers. Split seven diamonds on the cursor while each peer takes a different stack. Restart and check all three slot layouts, the empty cursor, the cart title and a fresh cart claim for the second owner. Compare the open and closed markers from two graphical clients separately.
- **[review]** The current server exposes the plain display name of a renamed cart. Check name styling and a custom name identical to the vanilla cart title when rich entity names are available. Lootr 1.26.43.126 also supplies an optional Jade hover callback for suspicious sand and gravel. The stock companion check runs without Jade.
- **[review]** Enable tick-managed refresh, open a claim with a stack on the cursor and let the timer expire. Expect the screen to close, the stack to return exactly once and the next opening to show refreshed loot. With open-only refresh, the screen remains usable until reopened. Have an operator reset the timer while another player keeps the screen open; the reset must extend the current deadline. Check the visual refresh/decay markers and source status feedback manually.
- **[review]** Deposit two separately named stacks of the same item, split one with right-click, merge it back and restart before withdrawing both. The exact-preimage protocol regression preserves both custom data markers and all ten diamonds; inspect the actual names and cursor prediction with an official client.
- **[review]** On a disposable test world, reconnect after a native-menu checkpoint crash and inspect the split stack on the cursor, the remaining chest stack and the other player's fenced claim. The protocol scenarios pass all four crash boundaries, interrupted recovery and the archive fence with exact component/count assertions; official-client cursor rendering remains unchecked. For world-item throws, see the native-menu checks below.

## Durable native-menu world drops (#484; pending graphical client)

- **[review]** Use the `abi_inventory_menu` fixture on a disposable world with two survival players and a solid landing platform. Fill the source player's inventory. Open the saved menu, hover its seven custom-data-marked diamonds and press Ctrl+Q to throw the stack. Confirm the slot empties, the correct item model and stack appear in the world, and another player can pick up exactly seven.
- **[review]** Reopen the managed menu with a fresh claim, right-click the seven diamonds to hold four, and click outside the window. Confirm the cursor empties, three remain in the menu, and exactly four appear in the world. Repeat the outside-window right-click to throw one item, and verify normal client cursor correction, pickup animation, sound, and stack tooltips.
- **[auto]** Repeat the full-stack throw with forced process termination before entity persistence, after entity persistence, after outbox retirement, and after source commit. Before source recovery, a second player must not see the item or alter the fenced claim. After recovery and another restart, the second player must see one exact entity, pick it up once, and retain that stack after restart without a resurrected world entity.
- **Evidence (not a check):** Automated evidence: all four crash scenarios pass, including the managed outside-window cursor throw, exact NBT, second-player pickup and repeated restarts. The six checkpoint, Corpse and Refined Storage regressions also pass. These tests do not establish official-client rendering, sound, or cursor animation.

## Legendary Monsters 2.2.4 (#35)

The Java 26.3 harness checks [equipment and egg models](../tests/client/legendary-monsters-equipment-models.txt) and [bottle flight and impact](../tests/client/legendary-monsters-bottle-impact.txt). The visual comparisons below still need a player to check them against the original release.

- **[review]** With local 2.2.4 assets staged by `scripts/stage-legendary-monsters-assets.py`, compare the Somber Key in the inventory and hand, the Atom Splitter on the ground and in an item frame, and both color layers of the Flameborn Guard and Cloud Golem eggs. The Resurrected Javelin, Shattered Greatsword and Tesseract still need their custom held renderers. The Soul Great Sword still needs its parry and summoning states.

- **[review]** Throw a Bottle of Annihilation at a mob and at a wall. Compare the arc, camera-facing item, glass break sound and upright green flame against 2.2.4. Only a directly hit living target should take one damage and burn for five seconds. A nearby mob should be unaffected. Throw again in Creative and verify the stack count stays unchanged.

- **[review]** Receive a Chorusling strike and compare the released Chorus Infection effect presentation and duration. The native attack, expiration, saved effect and clearing passed the fresh/restart protocol scenario; custom effect icons and the fruit's consumption-triggered infection (#1025) remain pending.

- **[review]** Craft Shulker Helmet, Chorus Mask, Mossy Chestplate and Withered Ribcage. Compare original models, Epic rarity, tooltips, enchantability and applicable trims (Shulker Helmet is absent from the released trim tag). Equip and remove the Shulker, Mossy and Withered pieces while affected by levitation, poison and wither respectively. The native scenario verifies four recipes, exact attributes, worn-only removal and restart; the release's unreachable night-vision branch and unused Chorus Mask infection helper are intentionally not activated. Mossy key ability, custom wearable geometry and client tooltip styling remain open.
- **[review]** Craft Atmospheric Boots and Blastproof Helmet from the original recipes, equip each piece and compare its item/worn model, tooltip, Epic rarity, armor attributes, trim behavior and lack of wear with 2.2.4. Fall damage is halved only with the boots on the feet; both explosion damage types are multiplied by 0.65 with the helmet on the head, before ordinary armor mitigation. Protocol scenario v2 verifies the recipes and damage controls before and after restart; original models and tooltip presentation remain unchecked.
- **[review]** Compare the Indestructible Block's full-cube appearance, black map color, stone sound and finite mining duration against 2.2.4. Protocol scenario v2 confirms survival placement, no mining tags or loot, piston push/pull refusal, restart persistence and ordinary TNT resistance; no claim of graphical verification.
- **[auto]** Apply weakness and slowness while carrying Annihilator boots, then equip them and verify both effect icons disappear while unrelated effects remain. Reconnect wearing the boots and repeat. The protocol scenario verified attribute recovery, the carried/unworn controls and restart behavior; icon and tooltip presentation remain unverified.
- **[review]** Upgrade each Netherite armor piece with the Annihilator template and a Portal Shard. Check all four original item and worn models, Epic rarity, enchantment and trim presentation, fire resistance and lack of wear. Equip the set and reconnect; compare the displayed armor attributes with the source. The protocol scenario verifies the four smithing recipes, consumed inputs and equipped identities/attributes across restart. Special abilities and original wearable geometry remain open.
- **[review]** Craft eight Bottles of Annihilation from one eye of ender and one glass bottle, then craft the Annihilator upgrade template using one bottle, four Enderitium ingots and four end stone. Compare original item models, rarity and template lore styles; the bot verified both recipes and restart persistence, not the armor upgrades or projectile effects.
- **[review]** Craft the Knight's Sword from two blade halves and a stick, compare its original model, durability and attribute tooltip with the released JAR, then reconnect while holding it. The bot verified the recipe, item persistence and both source modifiers after hotbar reselection; initial login modifier restoration remains #610.
- **[review]** Craft a Somber Key from a blade and ring. Compare its original model, Epic rarity, 350 durability and attack attribute tooltip. Damage it, then repair it with a Gold Block (a Gold Ingot must not repair it); reconnect and compare the held item. The protocol scenarios verified crafting, repair, configured attack attributes, restart persistence and actual breakage at 350 wear. Original presentation remains open.
- **[review]** Place a Somber Trapdoor, then click the side with a Somber Key (no consumption), click the center (one key consumed in survival, retained in creative), and walk through after 23 game ticks. Compare all nine cells, clockwise placement, the source opening animation, chain sound, lightning/rings, gold proximity text and the tooltip. Reconnect during and after opening, and dismantle the center in creative. Bot scenarios verified the nine-cell state transitions, actual collision, key accounting, both restart paths, text and creative removal; original animated rendering, particles, styling, tooltip and open outline are still unverified.
- **[review]** Equip an Anchor Handle, compare the original model, attack tooltip and 250 durability; repair with iron, then smelt another handle into a Molten Metal Ingot. Check furnace experience and enchantment eligibility against the release. Protocol scenarios verified attributes, repair, wear, smelting output and restart.
- **[review]** Compare all six stair and wall families with the released models. Check upper/lower stairs, all corner rotations, waterlogged shapes, wall post suppression and low/tall arms beside vanilla and custom blocks, inventory models and collision. The bot verified representative stair and wall state transitions, wall display packets, recipe unlocks, loot and restart; actual textures, stonecutter selection and mining timing remain unverified.
- **[review]** Craft and stonecut all six released slab families. Place lower and upper halves, merge matching slabs, place a single slab into water and verify collision, textures, sounds, map color and restart. The source loot tables return one slab even from a double; compare actual survival mining with that behavior. The bot verified representative placement, consumption, loot-table output and persistence, while graphical rendering and stonecutter selection remain pending.
- **[review]** Supply the legally obtained original asset pack. Compare the original models, sounds, localized names and tooltip styles for the ported materials, equipment, blocks and thirteen spawn eggs. Place eggs in survival and creative, including obstructed spaces; check exact species, carrier-independent appearance, collision, stack consumption and saved state after reconnect. The native protocol scenarios check identity and gameplay; original models, animations, hitboxes and egg tints are not established by them.
- **[review]** Insert each of the three released music discs into a jukebox, listen for its own track, inspect the localized title and epic rarity, eject it and restart with a disc still inserted. Compare playback and comparator behavior with the source. The bot verified exact record IDs, survival consumption, strength 15 and persistence; it cannot hear audio or inspect the graphical tooltip.
- **[review]** Fight the ported Ambusher, Spiky Bug, Bomber, Chorusling, Wandering Eye, Warped Fungussus, Fractured, Fractured Apostle, Flameborn Warrior, Flameborn Guard, Dune Sentinel, Haunted Guard and Haunted Knight. Compare attack telegraphs, movement, knockback, targeting, models, collision, sounds, particles and death animation with the source. Test two players and a reconnect mid-attack. Spawn Bomber naturally in desert and Chorusling in the End, and compare the negative-control placements. Refer to the mod's INTEGRATION.md for the missing generic APIs and server-side regression evidence; do not treat these manual checks as completed.

## Carrier overflow (issue #170; pending)

- **[review]** Load Create and New Age together and place late-registered New Age blocks (carbon brushes, generator coil, energiser, magnets) in every facing. Expect the right model, rotation and selection box, and the block hidden by no stray jukebox or dispenser model. Push one with a contraption and check it still renders while moving.

- **[review]** Refined Storage ghost slots (#232): open a Pattern Grid, pick up oak planks, and click a 3x3 cell. Expect the cell to show one plank and the planks to stay on the cursor through the menu refresh, with no flicker of the stack returning to the inventory. Click the cell empty-handed and expect it to clear. Repeat in the processing editor (counts copy with the stack). The bot verifies the saved ghosts and cursor contents; client-side prediction and rendering need a real client.
- **[auto]** Refined Storage fuzzy crafting: place oak plank ghosts in slots 41 and 44 of a Pattern Grid. An exact stick pattern must refuse stored birch planks; switch slot 35 from gray to lime dye, restart, encode and install the fuzzy pattern, restart again and craft four sticks from two birch planks. [Scenario](../tests/scenarios/refinedstorage-fuzzy-pattern.txt). The [selected-recipe client scenario](../tests/client/refinedstorage-selected-fuzzy-placement.txt) cycles conflicting results, enables fuzzy matching, installs the selected emerald pattern, restarts and crafts with stored birch planks. Verify source-specific presentation separately.

- **[auto]** Refined Storage disk upgrade: put a 1k Storage Disk holding items and a 4k Storage Part in a crafting table. Expect a 4k Storage Disk in the result slot; take it and check the 1k Storage Part stays in the grid, the recipe book shows the recipe, and the new disk shows the same items in a Grid. Bot verifies the contents, tier and returned part.

- **[auto]** Refined Storage recursive autocrafting: with one oak log in storage, install planks and crafting table patterns in an Autocrafter and click the crafting table. Expect the action bar to say the task started and a crafting table to appear in the Grid within a second, with the log gone. Click it again and expect "Missing resources for this craft". Bot verifies the outcome; check the menu indicators (clock while a task runs, red dye to cancel) in a real client.

- **[review]** Refined Storage processing autocrafting: put an Autocrafter on top of a fuelled furnace and an Importer under it into External Storage. Encode a raw iron to iron ingot processing pattern, install it, store one raw iron and click the pattern. Expect the raw iron to appear in the furnace, then the ingot in the External Storage chest, and the clock indicator to clear. Bot verifies the items and the task state; check the menu and furnace visuals in a real client.

- **[review]** Refined Storage processing alternatives: in a Pattern Grid in processing mode, put a birch log in an input and charcoal in an output, then click the name tag. Expect the birch log to glint and its item tags to replace the catalogue, each named #tag and shown by another member (birch wood for #minecraft:birch_logs). Click #minecraft:birch_logs and expect it to glint; click the name tag again to return to the catalogue. Bot verifies the slots and that the task runs on stored birch wood; check names, glints and tooltips in a real client.

- **[review]** Refined Storage Autocrafter lock mode: open an Autocrafter and click the tripwire hook. Expect it to cycle through repeater, hopper, chest, redstone block, redstone and back, each named after a v3.2.1 lock mode, and to glint while the Autocrafter is locked (for example in the hopper mode while the container it faces holds items). Bot verifies the icons and lock state; check names and glint in a real client.

- **[review]** Refined Storage chained Autocrafters: face one Autocrafter into another facing a machine, install a processing pattern in the first, and set the machine-side one to lock until all outputs are received. Request two iterations; only one input enters the machine before the output is returned. Restart while waiting and check the machine-side lock survives. Return both outputs in succession; the tasks on the pattern owner finish and the machine-side lock clears. Bot verifies inputs, output counts, restart, completion, chain indicators and absence of a member lock control. Check that both menu titles name the same machine, chain tooltips distinguish head and member, and the head's lock button glints in a real client.

- **[review]** Refined Storage request screen: with patterns installed for something not stored, open a Grid and expect that item to glint. Click it and expect red and green panes around the item, a preview below with Available, To craft and Missing lines in each tooltip (missing ones glint), Max on the hopper, and Start on lime dye or a barrier whose name says why not. Bot verifies slots and counts; check tooltips, names and glints in a real client.

- **[auto]** Refined Storage Grid view type: click the chest in slot 50 of a Grid. Expect it to become a crafting table named Autocraftable and the list to show only craftable items, then a barrel named Non-autocraftable showing only the rest. In the autocraftable view, clicking a stored item opens the request screen instead of taking it out. Bot verifies the slots; check the names in a real client.
- **[auto]** Refined Storage item registry sorting: cycle slot 51 from quantity to name to ID (comparator) to last modified (clock). With dirt and cobblestone in storage, ID ascending puts dirt first (55 before 62); descending reverses that order. Reopen and restart to verify the saved ID choice and direction. [Scenario](../tests/scenarios/refinedstorage-grid-sorting.txt). The separate fluid page and original client sprites remain pending.

- **[review]** Refined Storage Detector: place a Detector next to a Controller and redstone dust beside it. Expect the dust to connect, the Detector to look like a target block, and the dust to light while the network's count of the filter item matches the mode (set the filter by using the Detector with the item). Bot verifies the state, a lamp, the menu and restart.
- **[auto]** Refined Storage fluid Detector: select the fluid alternative using slot 53, copy a water bucket to the ghost and set the threshold to one bucket. Use slots 36–41 to adjust by decimal increments, verify the displayed amount, equal/above mode signals against stored mB, restart persistence and no consumption of the cursor. [Protocol scenario](../tests/scenarios/refinedstorage-detector-fluid.txt).

- **[auto]** Refined Storage Destructor: craft a Fortune I upgrade from a Fortune I enchanted book (top middle), bookshelves, quartz enriched iron and an upgrade; expect a Fortune II book not to match it. Craft the Silk Touch upgrade and expect it to need a book without silk touch, as in v3.2.1. Install fortune in a Destructor facing diamond ore and expect extra diamonds in the Grid over a few breaks. Expect the menu's upgrade slots to return an upgrade to your inventory when clicked. Bot verifies breaking, filters, silk touch, pickup and the upgrade drop.

- **[auto]** Refined Storage Crafting Grid matrix: put real items into the 3x3 slots of a Crafting Grid (drag, right-click one at a time, shift-click from the inventory). Expect the result to appear within a tick, clicking it to add one craft to your inventory, the chest to craft a stack, and cells to stay filled while the network has more of the item. With two players on one Grid, expect each to see the other's changes. Bot verifies slots and counts; check dragging, shift-click and the cursor in a real client.
- **[auto]** Refined Storage recipe remainders: put a generation-zero written book in matrix slot 40 and a writable book in slot 44. Craft the copy: the original must stay in slot 40, the writable book must be consumed and the delivered copy must have generation one. Restart and verify both books retain their separate generations. [Scenario](../tests/scenarios/refinedstorage-crafting-grid-remainders.txt).
- **[auto]** Refined Storage fluid sorting: store two buckets of water in a Drive and one bucket of lava in a Storage Block. Open the Grid fluid page and compare quantity, name, last-modified and direction controls with the item page. Withdraw one bucket of water and verify last-modified changes; restart and verify preferences and ordering persist. Numeric fluid ID uses the live registry (#999): water (2) precedes lava (4) in ascending order, and descending reverses them. Protocol scenario passed; [Real-client ID sorting scenario](../tests/client/refinedstorage/fluid-registry-sort.txt) passed 54/54 steps on engine f05c7b13d, with ascending/descending screenshots inspected and preferences verified after restart. [Scenario](../tests/scenarios/refinedstorage-fluid-grid-sorting.txt).
- **[auto]** Refined Storage wireless fluid access: bind a charged Wireless Grid, deposit a filled bucket through its inventory selector, return to the item page and open fluid storage. Verify extraction into a single or stacked empty bucket, the battery cost once per successful exchange, and no debit for missing buckets or stale inventory. Restart, reopen from offhand and verify stored fluid and energy. Check range and permission refusal with a graphical client. [Scenario](../tests/scenarios/refinedstorage-wireless-fluids.txt).
- **[auto]** Refined Storage multi-cell bucket exchange: deposit a single bucket into two partially full fluid blocks and extract a bucket from 400 + 600 mB. Reject 999 mB aggregate capacity or stock without changing either cell or the inventory. The real-client scenario passed 81/81 steps on engine d5dc22ff5, including both inventory screenshots, restart, and no rendering errors. The crash scenario passed all three journal boundaries and repeated recovery; the wireless scenario verified both cell debits and one FE charge. [Client scenario](../tests/client/refinedstorage/fluid-bucket-multicell.txt), [crash scenario](../tests/scenarios/refinedstorage-fluid-bucket-multicell-crash.txt).
- **[auto]** Refined Storage Crafting Grid fluids: deposit a water bucket and leave two planks in the real matrix to produce sticks. Open the fluid page from catalogue slot 34, withdraw water and return without disturbing the matrix. Restart and repeat navigation, then craft the sticks. Bot scenario verifies both matrix and bucket contents. [Scenario](../tests/scenarios/refinedstorage-crafting-grid-fluids.txt).

- **[review]** Refined Storage Autocrafting Monitor: start two crafts, then open an Autocrafting Monitor on the network. Expect each task in the top row with a percentage, state and "Running for mm:ss" in its tooltip, the first one glinting. Its items below have Extracting, Stored, Processing, Scheduled or Crafting lines; with nothing in front of a processing Autocrafter, the output glints with "No machine found". A task with over 36 status resources exposes separate Previous items and Next items arrows; selecting the task resets its item page. The barrier named Cancel cancels the glinting task and the TNT named Cancel all cancels the rest. Bot verifies slots and counts; check tooltips, names and glints in a real client.

- **[review]** Refined Storage live monitor: leave a wired or wireless monitor open while tasks change. Counts and progress should update without reopening. When a selected task disappears, its slot and Cancel become empty; select a remaining task before cancelling it. Check that shift-clicking inventory items cannot put them in the monitor, and that leaving wireless range prevents further use. For a processing pattern sent through chained Autocrafters into a barrel, check the processing ingredient tooltip names the barrel before and after restart. The bot checks live item counts, removed task slots, cancellation and machine-detail persistence; client appearance and interaction remain to be checked. The stock menu shows the machine name as lore without a separate machine icon.
- **[auto]** Refined Storage configured wireless range: the [wireless scenario](../tests/scenarios/refinedstorage-wireless-config.txt) installs [the range settings](../tests/fixtures/refinedstorage/range.toml) automatically. Check the Transmitter menu reports 6 blocks, then 9 after installing a Range Upgrade. Wireless access must fail at 7.5 blocks before the upgrade, succeed afterward, and fail beyond 9 blocks. The protocol scenario verifies access and restart; the displayed title remains a graphical client check.
- **[auto]** Refined Storage default wireless range: the [real-client scenario](../tests/client/refinedstorage/wireless-transmitter-range.txt) passed 121/121 steps on engine 5390dc5ea. Actual survival use consumes one range upgrade, changes the Transmitter menu from 16 to 24 blocks, permits access to seven stored diamonds at 20 blocks and refuses access at 28 blocks. Restart preserves the installed upgrade and connectivity; menu removal returns exactly one upgrade, restores the 16-block title and prevents access at 20 blocks without changing the stored diamonds. All three screenshots were inspected. Release artwork and the separate configured-range title check remain outstanding.
- **[review]** Refined Storage creative wireless items: give two Creative Wireless Grids or two Creative Wireless Autocrafting Monitors; they must occupy separate slots. Bind one of each to a Controller and open the respective named Grid and Monitor through a powered Transmitter. Restart and reopen both; disconnect or invalidate the network and verify access is refused. The protocol scenario verifies binding, catalogue and monitor slots, invalid topology and restart; official-client item appearance and titles remain unchecked. [Scenario](../tests/scenarios/refinedstorage-creative-controller.txt)
- **[review]** Refined Storage wireless batteries: bind a charged ordinary Wireless Grid, open it and withdraw a stored item; each operation consumes 5 FE by default. Replace the opening item while its menu is open and verify a stale click cannot withdraw or debit the replacement. Bind a charged item, move it to the offhand and open there; restart and verify its remaining FE. An exhausted ordinary item reopens an inactive empty screen. These Grid interactions have passed the real-client scenario (105/105 steps), including exact charge and item conservation. The monitor consumes 5 FE for opening and for a successful cancellation; graphical Monitor interaction is covered by the following scenario. Release battery bar and energy tooltip remain outstanding (#1949). [Protocol scenario](../tests/scenarios/refinedstorage-wireless-item-energy.txt), [client scenario](../tests/client/refinedstorage/wireless-item-energy.txt).
- **[auto]** Refined Storage Importer/Exporter upgrades: open an unupgraded port and check its title reports 1 item per 9 ticks. Install a Speed Upgrade and check 1 item per 7 ticks, then a Stack Upgrade and check 64 items per 7 ticks. The server scenario verifies the default cadence, paid stack transfer and persistence across restart; check the title and upgrade interaction in a real client.
- **[auto]** Bound Wireless Autocrafting Monitor battery and cancellation: the [real-client scenario](../tests/client/refinedstorage/wireless-monitor-energy.txt) passed 128/128 steps on the corrected wire-projection server. It encodes and installs a processing pattern, starts two tasks, opens an exhausted monitor while both exist, confirms invisible tasks and inert cancellation, then opens a charged monitor and cancels one task, restarts, cancels the remaining task at zero energy and verifies the inactive view stays open and reopens. The exact 20→15→10→5→0 FE sequence, original custom marker and return of two cobblestones pass. Four screenshots inspected; stock carrier/menu artwork remains a separate presentation task. The separate [inactive wireless scenario](../tests/client/refinedstorage/wireless-inactive.txt) passed 90/90 steps (four screenshots inspected on engine 5390dc5ea): unbound, out-of-range and zero-charge Grid openings and unbound Monitor openings expose no resource or cancellation authority, preserve the stored diamonds and debit the configured opening cost. Creative unbound Grid opens without a battery.
- **[review]** Refined Storage Exporter scheduling: cycle the slot-47 clock through default, round robin and random. With two physical External Storage barrels and a stack upgrade, configure emerald then diamond and check round robin fills the destination emerald/diamond/emerald despite diamond occupying the first source slot; the initial emerald quota spans both barrels. Restart and check the saved mode. [Scenario](../tests/scenarios/refinedstorage-exporter-scheduling.txt). Graphical indicators remain pending.
- **[review]** Refined Storage Regulator Upgrade: use the item to open its amount/filter menu, copy a diamond from the cursor without consuming it and set the amount to 11. Install it in an Importer; 26 diamonds across two source slots must stabilize at 11 remaining. Install a second regulator for 5 diamonds in the Exporter; the destination stops at 5, refilling to 5 after restart and consumption. [Scenario](../tests/scenarios/refinedstorage-regulator.txt). Select the fluid alternative in slot 5, copy a water bucket, adjust the amount to 1.101 B with slots 39 and 41, install the regulator, restart and retrieve it. Switching back to an item ghost preserves the displayed amount. [Fluid configuration scenario](../tests/scenarios/refinedstorage-fluid-regulator.txt). Check graphical layout, tooltips and stack editing in the stock client; actual fluid regulation is pending.
- **[review]** Refined Storage Wrench: rotate an Exporter north to south to west, retaining its diamond filter. A fallback card denying BUILD prevents rotation before and after restart; removing the restriction permits west to east. [Scenario](../tests/scenarios/refinedstorage-wrench.txt). Check stock-client item model and orientation; vertical display roll, dismantling and original sound remain pending.
- **[review]** Refined Storage Exporter Autocrafting Upgrade: install one upgrade and a regulator for nine planks. A disabled Autocrafter with three logs and a four-plank pattern must have exactly one persistent twelve-output task before and after restart. Enable it and verify twelve planks in digital storage and no repeat task. [Scenario](../tests/scenarios/refinedstorage-exporter-autocrafting.txt). Actual delivery of digital crafting output to the physical destination and graphical upgrade status remain pending.
- **[review]** Refined Storage directional connections: place an Importer on the west face of a block; its operating direction points east into that block. Place a Grid while facing a controller and check its screen points towards the player. A Wireless Transmitter attaches only through its support, and two adjacent controllers separated by an Importer's operating face remain independent. The server scenario verifies placement, network isolation, rejection of a cable joining both controllers, and persistence after restart; check the visible orientation in a real client (vertical screen roll is not yet represented).
- **[auto]** Refined Storage player storage transactions: in survival, install eight disks into one drive and verify each disappears from the held slot. A ninth must stay in hand. With an empty hand, sneak-use the drive and verify one disk returns to the inventory. Fill the inventory while a Grid or Drive menu is open, click a stored item or disk, and verify the refusal leaves the displayed storage unchanged. Free one slot and retry; the item must arrive directly, with disk contents preserved across restart. These are protocol-bot and server-NBT checks; the capacity and refusal-message cases still need real-client execution.
- **[auto]** The [real-client Grid transaction and restart regression](../tests/client/refinedstorage/grid-transfer.txt) for #1433 passed 80/80 steps on Java 26.3: persistent player transactions enabled, one held 1k disk installed and consumed, ten diamonds deposited, exact disk NBT retained across restart, the restarted Grid showed ten diamonds, and a native menu click returned exactly ten to the player's hotbar while emptying the disk. All three screenshots were inspected; the success action bar, Grid contents and returned inventory stack are visible. The invalid vanilla barrel item-model reference was corrected; no render diagnostics remained. Released Refined Storage models and menu layout are still outstanding, not established by this scenario.
- **[review]** Refined Storage device upgrades: install a custom-named Speed Upgrade in an Importer and Exporter, Silk Touch in a Destructor, and Range plus Creative Range in a Wireless Transmitter. Open each device and check its upgrade slots. Fill the inventory and attempt to remove an upgrade; it must remain installed until a slot is free. Restart and remove the remaining upgrades, preserving their components. Verify the transmitter reaches beyond its ordinary range with the creative upgrade, then loses that access on removal. Mine the transmitter in survival and check the remaining range upgrade drops. The protocol and NBT checks cover installed stacks and item conservation; official-client menu, icon, and tooltip appearance are pending.
- **[review]** Refined Storage digital storage configuration: open a Disk Drive or Storage Block, copy a damaged sword into a ghost filter, and verify the cursor stack is retained. Toggle fuzzy matching, insertion and extraction priorities, access mode, redstone mode and allow-list overflow voiding. Check the slot tooltips and actual routing through the Grid, including visibility of insert-only storage and unchanged inventory on refusal. Restart and confirm the saved choices. Protocol scenarios cover routing, cursor contents, redstone, direct deposits and restart; check the stock-client presentation manually.
- **[review]** Refined Storage digital fluid filters: in a Drive and Fluid Storage Block, set a water bucket as an item ghost, then switch slot 50 to the fluid alternative and add it in another slot. Confirm only the fluid ghost allows water storage in allow-list mode, neither ghost consumes the real bucket, and clearing the fluid ghost after restart redirects water to the other eligible storage. Inspect the fluid and legacy labels in the official client. [Protocol scenario](../tests/scenarios/refinedstorage-digital-fluid-filter.txt).
- **[review]** Refined Storage redstone modes: cycle the Importer, Exporter, External Storage, Destructor and Autocrafter through ignore (lever), high (redstone torch) and low (redstone dust), then return to ignore. In low mode, apply a neighboring redstone block and confirm operation pauses; remove it to resume. The protocol scenario verifies the Importer and External Storage low-mode transfer and saved selections across restart. Check the device menus and icons in the graphical client. [Scenario](../tests/scenarios/refinedstorage-redstone-modes.txt)
- **[review]** Refined Storage Constructor: install a marked stack upgrade, place exact-component ghost filters in slots 0 and 7, select round robin and high-redstone drop mode, and supply a signal. Check that only the matching resources emerge as real item entities, that input inventory is conserved, and that restart preserves settings and the exact paid upgrade. Rotate through horizontal and vertical faces and verify that drop position and upward-biased random spread match the released dispenser behavior. Check autocrafting-upgrade task deduplication with a disabled Autocrafter, then enable it after restart. Reopen the menu after each attempted operation and verify row two indicators (red pane for unavailable noncraftable resource, crafting table for an existing/started craft, yellow pane for missing recipe inputs); filter replacement must not copy the old resource's status or consume the cursor. Live indicator refresh while a ghost menu is open requires #362. Supported single-cell placement is verified by the [real-client placement scenario](../tests/client/refinedstorage/constructor-placement.txt): 53/53 steps, both screenshots inspected, non-consuming ghost filter, exact one-item debit, occupied target and restart persistence. The [server placement](../tests/scenarios/refinedstorage-constructor-placement.txt) and [crash recovery](../tests/scenarios/refinedstorage-constructor-placement-crash.txt) scenarios also passed, including all three transfer crash boundaries. Complex placement (#1986) passed the [real-client scenario](../tests/client/refinedstorage/constructor-complex-placement.txt) on engine 5390dc5ea (93/93 steps, three screenshots inspected): blocked door placement retains both items, successful placement debits one and preserves both halves through restart; named barrel retains seven diamonds in slot 5 through restart. Fluid/firework strategies, original status sprites and release artwork remain pending. [Drop scenario](../tests/scenarios/refinedstorage-constructor-drop.txt), [autocrafting scenario](../tests/scenarios/refinedstorage-constructor-autocrafting.txt).
- **[auto]** Refined Storage Destructor ghost slots: pick up a damaged sword in the menu, click filter slot 7, and return the sword to the inventory. The filter must retain its damage component and leave slot 0 empty. Restart, then clear slot 7 with an empty cursor. The protocol scenario verifies cursor and inventory conservation, exact saved components and position across restart; graphical-client presentation remains unchecked. [Scenario](../tests/scenarios/refinedstorage-destructor-ghost-restart.txt)
- **[auto]** Refined Storage port and Detector filters: repeat the same non-consuming cursor operation in Importer, Exporter, External Storage and Detector menus (slot 7 for ports, slot 0 for Detector). For Drive and Storage Block menus, use filter slot 16 and verify slot 9 remains empty. Check each survives restart and that clearing a ghost leaves the real sword unchanged. Protocol coverage is in [port ghost restart](../tests/scenarios/refinedstorage-port-ghost-restart.txt) and [digital policy restart](../tests/scenarios/refinedstorage-digital-policy-restart.txt); official-client presentation remains unchecked.
- **[review]** Refined Storage Configuration Card: copy an Importer with a marked speed upgrade and configured filter, reject an Exporter, then apply to another Importer with and without matching inventory upgrades. Confirm only matching upgrades are consumed, the card survives restart and sneak-use in air clears it. Verify the actual item and messages in a stock client. Autocrafter upgrades must retain their components through indexed removal, full-inventory refusal, restart and mining. [Card scenario](../tests/scenarios/refinedstorage-configuration-card.txt), [upgrade scenario](../tests/scenarios/refinedstorage-autocrafter-speed.txt).
- **[review]** Refined Storage Disk Interface: check its six cartridge slots, typed item/fluid filter ghosts, redstone and direction controls, and exact cartridge retrieval after restart. With a powered Controller, an already-ready input advances into the first free output; no cartridge moves when the outputs are full. A blocked resource remains on its cartridge, while a later ready input can proceed. In extract mode an empty or fully filtered digital network completes an input. Switch the slot-47 resource selector to fluid alternative and configure a water bucket without consuming it; it must remain distinct from a water-bucket item ghost across restart. The survival protocol scenario passes paid cartridge and upgrade installation, full-input refusal, exact components and restart with host fix #614. Digital item round-trip, partial fluid transfer and extraction readiness passed on engine tree 43de53c406ca; the real 26.3 client passed all 63 steps of [disk-interface-transfer](../tests/client/refinedstorage/disk-interface-transfer.txt), including exact tagged contents, output slot and survival retrieval after restart. Both screenshots show the disk in the expected slot of the stock menu/inventory. Release-specific artwork and layout, remaining interactive controls, external transfers and crash-atomic destruction remain unchecked. [Atomic scenario](../tests/scenarios/refinedstorage-disk-interface-atomic.txt), [break scenario](../tests/scenarios/refinedstorage-disk-interface-break.txt), [fluid capacity scenario](../tests/scenarios/refinedstorage-disk-interface-fluid-capacity.txt), [settings scenario](../tests/scenarios/refinedstorage-disk-interface-settings.txt), [completion scenario](../tests/scenarios/refinedstorage-disk-interface-completion.txt), [extraction readiness](../tests/scenarios/refinedstorage-disk-interface-extract-readiness.txt), [fluid ghost scenario](../tests/scenarios/refinedstorage-disk-interface-fluid-ghost.txt).
- **[auto]** Refined Storage clear-to-inventory: put seven diamonds in a Crafting Grid cell, fill the inventory, and click the chest in slot 35. Nothing should move while inventory is full. Free four spaces in an existing diamond stack, click again, and expect three diamonds to remain in the cell. Restart, free another slot, and click to receive the final three. Protocol checks cover the exact counts and restart; check menu synchronization and tooltip in a real client.
- **[auto]** Refined Storage last-modified sorting: deposit emeralds into a drive, then diamonds into a Storage Block. Cycle the sorting type to the clock and check that ascending shows emeralds first; withdraw part of the emeralds and check that their timestamp moves them last. Reverse sorting, eject and reinstall the disk, then restart and verify the order and preference. The bot verifies order, player tracking NBT and restart. Check the clock tooltip in the stock client.

- **[review]** Refined Storage security cards and manager: as Alice, place a Security Manager and install a bound card for Alice, then a fallback card. As Bob, open the Grid, then have Alice install a Bob card denying insertion and extraction. Verify that Bob's old menu cannot withdraw and that a held emerald stack cannot deposit. Restart, remove Bob's card and verify the fallback permits withdrawal again. Check the manager's slot labels, card editor permission icons, binding names, redstone switch and feedback on an official client. The two-player protocol scenarios verify card edits, paid installation, live policy enforcement and restart. BUILD integration uses the #540 host hook: test denied placement adjacent to a Grid's nonconnecting face, denied destruction, placer override at the manager only, and survival hand resync; [scenario](../tests/scenarios/refinedstorage-security-build.txt) passed fresh and through restart on engine eb9e79095841, including all 13 distinct world-state assertions and held-item conservation. Official-client presentation remains unchecked. Operator override remains dependent on #43.
- **[review]** Refined Storage fluid storage: install an item disk and a fluid disk in one Drive, deposit diamonds and a water bucket using a wired Grid, then deposit lava into a Fluid Storage Block. Check the Drive's separate item and mB totals, the fluid page button in Grid slot 48, fluid names and exact mB labels, and bucket exchanges without item duplication. Restart, eject the fluid disk and confirm the stored water leaves with it while lava remains in the Storage Block. Upgrade a filled 64B cartridge to 256B and verify the old part returns. Protocol scenarios cover inventory, quantities and restart; stock-client models and tooltip appearance remain unchecked. [Storage scenario](../tests/scenarios/refinedstorage-fluid-storage.txt), [upgrade scenario](../tests/scenarios/refinedstorage-fluid-disk-upgrade.txt).

- **[review]** Refined Storage Network Transmitter: the [real-client bridge scenario](../tests/client/refinedstorage/network-bridge.txt) passed 139/139 steps on engine 5390dc5ea. Actual survival use binds a marked Network Card with the receiver coordinates and dimension, consumes it on installation, inserts eleven diamonds across separated networks, and reconnects to the remote Grid after restart. Removing the receiver while the transmitter menu is open leaves redstone controls usable. Exact baked-model assertions cover inactive (lapis), unreachable (redstone) and active (emerald) states, including receiver replacement and card ejection after the scheduled status tick. All five screenshots were inspected; retrieval returns the original marked card and disconnects the network without changing the stored diamonds. The survival scenario also passed with host fix #614. Original artwork, stock menu title overflow and interdimensional links remain outstanding. [Topology scenario](../tests/scenarios/refinedstorage-network-bridge-topology.txt), [survival scenario](../tests/scenarios/refinedstorage-network-bridge.txt).
- **[review]** Refined Storage Controller: check charge-dependent models at 1%, 30%, and 40% of capacity, then connect a second Controller and check the invalid network turns off. Remove it and check the charge display recovers. The [real-client scenario](../tests/client/refinedstorage/controller-state.txt) passed 54/54 steps on engine 3d5cfacd4, including legacy state migration, all four charge thresholds, conflicting controller shutdown, recovery and both ordinary and Creative Controller models after restart with 400 FE preserved. Five screenshots were inspected: redstone, gold, diamond, conflict coal and restored diamond/netherite. These remain placeholder models; original artwork and wireless views across display changes remain pending. [Server scenario](../tests/scenarios/refinedstorage-controller-state.txt)
- **[auto]** Refined Storage Controller item charge: mine an ordinary Controller with 731 FE in survival, collect the actual block item, place it elsewhere and verify the menu and native state retain exactly 731 FE, including after restart. Check a fresh Controller starts empty. The native scenario and the 60/60-step actual-client scenario passed with engine feb69a5cb; both inventory and restored-menu screenshots were inspected. Original item artwork remains part of the Controller presentation review above. [Server scenario](../tests/scenarios/refinedstorage-controller-charge-item.txt), [client scenario](../tests/client/refinedstorage/controller-charge-item.txt).
- **[review]** Refined Storage Storage Monitor: configure an exact tagged iron ingot with the ghost slot, enable fuzzy display, and verify the cursor remains intact. Deposit matching ingots by using the block, reject a different component variant, and withdraw one or a stack via slots 46/45. Disable both directions with the high-redstone mode, restart and provide a signal to resume. Use slot 47 to select the fluid alternative, verify a water bucket ghost changes from an item to a fluid key, and test whole-bucket transfer and restart. Repeat a successful deposit with an empty hand within 500 ms: only matching component variants should leave the other inventory slots, and only matching filled buckets should be drained. After 500 ms or restart, empty-hand use opens the stock settings menu without depositing. All three protocol scenarios passed fresh and through restart on engine c2093b1b8cd1, including offhand and exact-component conservation, redstone and fluid quantities. For an empty craftable item, withdraw one to open the crafting request at amount one; disable redstone before Start, verify refusal, restore signal, start crafting and withdraw the crafted result after restart. Protocol acceptance passed on engine eb9e79095841. Front-face attack passed the native regression (side unchanged; 64 then one exact tagged ingot, pickup sound) on engine 3d5cfacd4. The 74/74-step real-client attack scenario verifies item withdrawal and restart, missing-bucket refusal, exact 1000 mB fluid withdrawal and pickup sound. The 75/75-step real-client crafting attack scenario verifies the settings ghost, real pattern encoding and installation, the amount-one request and successful withdrawal of four crafted planks. All six screenshots were inspected. Block-face rendering and released menu artwork remain unverified. [Crafting attack scenario](../tests/client/refinedstorage/storage-monitor-attack-crafting.txt). [Attack scenario](../tests/client/refinedstorage/storage-monitor-attack.txt), [Native attack scenario](../tests/scenarios/refinedstorage-storage-monitor-attack.txt). [Autocrafting scenario](../tests/scenarios/refinedstorage-storage-monitor-autocrafting.txt), [Item scenario](../tests/scenarios/refinedstorage-storage-monitor.txt), [fluid scenario](../tests/scenarios/refinedstorage-storage-monitor-fluid.txt), [repeat scenario](../tests/scenarios/refinedstorage-storage-monitor-repeat.txt).

## Nature's Compass 26.3-3.3.1 and Explorer's Compass 26.3-3.3.2 (#34)

- **[auto]** In the [biome category scenario](../tests/client/compasses-nature-tags.txt), inspect the Birch Forest tooltip after sorting by Tags. The two nested paths should show as one Amber Grove category. Filter by those words and select the result. The [seed-42 bot case](../tests/scenarios/compasses-nature-tags.txt) also checks the raw registry filter, sorted index and tracker. Client execution pending.
- **[auto]** Stage the two release jars with `scripts/pack-compasses.ps1`. The [climate scenario](../tests/client/compasses-climate.txt) checks that the rainfall and temperature labels fit, finds Birch Forest due west, and checks the settled needle sprites facing west and east. The [server scenario](../tests/scenarios/compasses-climate.txt) checks the sort order, tied negative temperatures and selection of Frozen Peaks on seed 42.
- **[review]** Compare needle animation with a vanilla compass and check the found item after changing dimensions. Its tracker should retain the original dimension and the dialog should avoid advertising a target at the same coordinates in the new dimension. Review group navigation and result messages. The tracking scenario now asserts baked item sprites and geometry against the vanilla model before and after a successful search.
- **[auto]** Set Nature's per-biome cost to three levels and Explorer's group and member costs to two and one/three levels. Verify the displayed cost, insufficient-funds refusal, XP debit once per accepted search, creative exemption, wear only on success, and a fresh stack after repair. The paid-search bot fixtures passed across restart. The [Java 26.3 tracking scenario](../tests/client/compasses-client-tracking.txt) passed 134/134 steps for crafting, selection, tracking, reconnect and restart. The inspected inventory capture showed 7- and 9-pixel wear bars, and the client asserted both widths again after restart. The [teleport scenario](../tests/scenarios/compasses-teleport.txt) verified both items, hand changes, deop, refusal of an unsafe landing and restart. In the sea-level tie Nature's Compass chose Y 65, and Explorer's Compass reached the desert pyramid at Y 63. The #2230 imported-start client scenario passed 32/32 steps and retained the exact tracker after reconnect.
- **[auto]** Inspect the global catalog tooltips in both dimensions, including an unplaced structure and a structure with no generating dimension from the catalog-only datapack. Wrong-dimension/unplaced selections must refuse before spending XP or altering the existing tracker. The protocol scenarios check global visibility, dimension switching, the tooltip metadata and rejection. The [Java 26.3 catalog scenario](../tests/client/compasses-global-catalog.txt) passed 46/46 steps after restart: both actual dialog buttons report the correct dimension metadata, reject selection, retain seven XP levels and leave the tracker absent and wear pristine. The catalog screenshot was inspected.
- **[auto]** The [Java 26.3 guarded teleport scenario](../tests/client/compasses-teleport.txt) passed 135/135 steps: creative without operator rights has no teleport button, an empty column refuses relocation, permission revocation and same-ID replacement invalidate an open action, and the persisted Nature's target lands at (-286.5, 65, 6.5) after restart. Explorer lands at (-1375.5, 63, -1759.5). The actual dialog and both landing screenshots were inspected. Both corresponding bot scenarios passed with an explicit Nature search origin to avoid randomized spawn offsets (#432).
- **[review]** In the [Explorer group order case](../tests/client/compasses-explorer-group-sort.txt), check that the two ring targets come before the two unplaced entries, followed by the weighted pair. The protocol case checks all six indices. The client case checks source-only filtering, button state, the unavailable tooltip and the clicked ring destination. Inspect the screenshot for order and clipping.

## Create More Recipes (issue #69; pending manual execution)

- **[review]** Place a Block Spout two blocks above dirt. Pipe 499 mB of water into the top: the dirt should remain unchanged. Increase the tank to 1000 mB and compare the nozzle movement, splash particles, fluid rendering, comparator signal and conversion to grass with the release. Check 500 mB remaining, then repeat across restart and reverse a pump to extract the remainder. Headless exact debit, target, restart, comparator, pipe, nozzle movement and display cleanup tests passed. [Scenario](../tests/scenarios/cmr-block-spout.txt). [Actual client](../tests/client/cmr-block-spout.txt) passed 75/75, including all three nozzle partials, half-block movement, splash, debit, restart and removal. Four frames inspected; dark nozzle parts (#1472) and fluid-box rendering remain open.
- **[review]** Use an empty cooler on a snow-golem spawner, place the filled cooler, equip/remove goggles, throw a snowball into it and feed a frozen cake. Compare hats, sounds, collision and fuel display at each cold level. Confirm goggles are not consumed and persist across restart; a snowball cannot downgrade special fuel. Headless capture from spawner, goggles, projectile and restart passed. Living snow-golem capture, pig rejection, stack/offhand and creative preservation pass [headlessly](../tests/scenarios/cmr-cooler-capture-living.txt); [actual client](../tests/client/cmr-cooler-capture-living.txt) 50/50 verifies capture input, both sounds, three released particle types and restart removal. [Particle packet scenario](../tests/scenarios/cmr-cooler-capture-particles.txt) verifies 40 of each directed particle, observer isolation, rejection and spawner capture after restart. [Cooler model scenario](../tests/client/cmr-cooler-models.txt) passes 45/45 with the released 38-quad cage sprite and geometry before/after restart; inspected frames show both held/hotbar models and the filled snowman head. [Scenario](../tests/scenarios/cmr-cooler-interactions.txt)
- **[review]** Run a powered mixer with ice and 1000 mB water. Idle and cooling states must not run the frozen recipe. Supply special fuel and compare the freezing effect, basin animation and packed-ice output. Headless ingredient preservation, exact fluid consumption and output restart passed. [Scenario](../tests/scenarios/cmr-cold-basin.txt)
 - **[review]** Place a filled cooler, equip goggles, use a creative blaze cake twice, add/remove a basin and place an adjacent stock ticker. Expect the lit bobbing head, small then normal goggles, active and super head variants, logistics hat and persistence after reconnect/restart. [Headless scenario](../tests/scenarios/cmr-cooler-head.txt) passed all fresh/restart assertions; initial lit head frames were inspected. The corrected [extended client scenario](../tests/client/cmr-cooler-head.txt) passed 64/64; all five frames were inspected and the lit head, centered goggles, active head, logistics hat and restart restoration were visible. The later 116-step combined run verified the two 24-quad flame meshes, changing UVs at full light, removal, and restored goggles. Compare the head from two opposite viewpoints. Each idle head should turn toward its viewer, then face the working direction with a basin overhead.
- **[review]** Mount a filled cooler, a Block Spout and a Smithing Press around a slime block on a bearing. [Survival and restart](../tests/scenarios/cmr-contraption.txt) verified rotation, no drops, fuel, goggles, 499 mB of water, extra tank data and both smithing stacks. The [Java client](../tests/client/cmr-contraption.txt) saw the nozzle and head before and after the turn. Four block displays were present while moving and none remained after settlement. The 116-step run also saw one moving head and none left over after settlement. [Train scenario](../tests/scenarios/cmr-cooler-conductor.txt) verified that only the cooler facing the controls gained a hat with a schedule, retained it at the destination and lost it when the schedule was reclaimed. Compare turns on both track axes and hat placement side by side with the NeoForge release (#2688).
- **[auto]** Feed a snow block and a frozen cake to the filled cooler. [Fuel effects scenario](../tests/scenarios/cmr-cooler-fuel-effects.txt) passed exact 20/50 directed particle counts, observer isolation, ambient particles, refusal and restart. [Actual client](../tests/client/cmr-cooler-fuel-effects.txt) passed 39/39 on the combined lit-head package; inspected frames show the regular snowflake burst, special ice burst, and lit freezing head with ambient particles after restart.
- **[review]** Select a depot and snowman cooler with the Mechanical Arm item, then place and power the arm. The cooler point must be deposit-only. Offer three snow blocks; one is consumed and two remain, including after restart. Offer frozen cake to upgrade the cooler, then replace it and offer powder snow to recover an empty bucket from the claw. Creative blaze cake remains untouched. Headless behavior and exact inventory/restart assertions passed; compare point highlight, claw animation, sounds and models with the release. [Scenario](../tests/scenarios/cmr-arm-cooler.txt)
- **[review]** Install the custom fan fixture, run a fan through a soul campfire and a real water block, and compare processing particles, airflow color and item animations for loose stacks, belts and depots. A waterlogged fence must not itself activate a custom liquid recipe. Headless exact output counts, priority over native haunting and loose-item restart passed; client particles and NeoForge oracle remain unchecked. [Scenario](../tests/scenarios/cmr-custom-fan.txt)
- **[review]** Place and rotate the Smithing Press above a depot or belt; compare shaft, moving head, held item, particles and audio with the release. Swap template on top and addition on the side; verify upgrade and trim display, restart mid-stroke and after output. Headless depot upgrade/trim, exact debit and NBT persistence passed; belt delivery and sided hopper input/extraction also passed across restart. [Live smithing role scenario](../tests/scenarios/cmr-smithing-roles.txt) passes effective datapack admission, exact debit, component preservation, restart and removal of a recipe. [Actual client hand swaps](../tests/client/cmr-smithing-roles.txt) passed with player saves enabled. The combined 137-step bearing and smithing run verified rejection before datapack activation, top and side transfers, output with retained custom data, remaining inputs and restart. Visual/oracle comparisons remain open. [Transport scenario](../tests/scenarios/cmr-smithing-transport.txt) [Scenario](../tests/scenarios/cmr-smithing-press.txt)

## CEI printer (issue #69)

- **[auto]** With the same three packages and server as the New Age Ponder run, the [book printer](../tests/client/cei-printer-book.txt) passed 69 steps and [machine models](../tests/client/cei-machines.txt) passed 61. These fixtures check the original baked models. The older overflow lighting fixture requires item displays, which this package set did not produce. Lighting on an overflow carrier remains unverified on this build.

- **[review]** Pump XP horizontally and through the top; verify bottom rejection, tank fill/empty, reverse extraction, ghost template, visible fluid/head motion and 125 mB enchanted-book debit. With the synthetic printing fixture verify 25 mB water per paper-to-two-books recipe and restart. Headless pipe, recipe, name and book scenarios passed. [Nondefault capacity](../tests/scenarios/cei-printer-capacity.txt) passes 6000 mB capacity and 155 mB book debit, restart and reverse-pump conservation. Repeat with registered dyes once #987 is available: written book, copy, banner, package address/pattern and colored name (250 mB); check exact color, sound, output and restart. Schematic copy additionally requires the actual filled schematic. [Pipes](../tests/scenarios/cei-printer-pipes.txt) [Recipe](../tests/scenarios/cei-printer-recipe.txt)

- **[review]** With Fabric 2.5.4 assets, place a printer facing each horizontal direction over a depot, click a named name tag in the front ghost slot (should retain the original), feed an iron ingot, and compare tank rendering, print head timing, sound and label. Supply 9 mB ordinary XP, then refill to 21 mB; expect exactly one renamed ingot and 11 mB remaining across restart. The headless scenario verifies name, template, fluid and restart; client appearance and other printing modes are pending.
- **[review]** Set an enchanted book with Efficiency II and Mending I as the ghost template, then feed a named ordinary book. At 124 mB ordinary XP it should wait; refill to 130 mB and expect the named enchanted book with both enchantments, 5 mB remaining, and the template retained. Compare head animation and tooltip; the headless scenario and [actual client](../tests/client/cei-printer-book.txt) pass the item, cost and two restarts (65/65 real-client steps). Both screenshots show the book and then the enchanted book, but the printer is abnormally dark (#1472); exact head animation and tooltip remain open.

- **[review]** Press one ordinary XP block and one super XP block separately on a powered depot. Expect one corresponding blank enchanting template each, with the release rarity, original model and no unconditional glint. Both item identities and persistence are verified headlessly; compare actual model, rarity and stored-enchantment glint/tooltip when filled.

## CEI Blaze Enchanter (issue #69; pending manual execution)

- **[auto]** [Overflow lighting and floor regression](../tests/client/cei-overflow-lighting.txt) (#1472): 47/47 real-client steps on Windows preview `d6eea6aea`, including exact printer, grindstone and drain models, sky light 15 in daylight, 0 in a sealed room, and 15 after reopening and restart. Both terrain-ready screenshots inspected: textured machines and continuous smooth-stone floor. No render diagnostics. Exact artifacts and report in the Create add-on acceptance ledger. Other overflow users require their own client regression.
- **[review]** [Real-client machine scenario](../tests/client/cei-machines.txt): the shared released cage conversion (#1387) passed 61/61 with the fresh Create package and CEI, including five exact 38-quad cage assertions and persisted 27/250 mB balances. All four screenshots inspected: textured cold/seething/restarted cages and continuous floor below them; printer/drain/grindstone remain dark with floor gaps on overflow carriers (#1472). [Native Create cage regression](../tests/client/create-blaze-cage.txt) passed 32/32 with the same Create package and server, including the original brazier sprite and 38 baked quads before/after restart. Animated heads, goggles and complete release visual parity remain separate checks.
- **[review]** [Real-client controls scenario](../tests/client/cei-enchanter-controls.txt): all 45 steps passed on engine `4b37bb0e192b`. The survival interaction opened the level dialog, three Tab presses focused Level 0, Enter committed the action, and the exact server level 0 and dialog description persisted after restart. Screenshots inspected; the native dialog is functional, but release scroll-value UI and cage geometry remain unverified.
- **[review]** [Floating stacks](../tests/client/cei-blaze-displays.txt): 44 real-client steps passed on engine `4b37bb0e192b`, including eight extracted model checks and four extracted rotation-change checks before/after restart. The inspected screenshots show both Forger inputs, the glinting replacement book, and the separate Enchanter/Classic stacks. [Headless lifecycle](../tests/scenarios/cei-blaze-displays.txt) verifies exact stack components, idle heights, replacement and cleanup without duplicates. Cage geometry, smooth partial-tick interpolation, ghost templates, classic animated book, hats and sound/particles remain separate visual work.
- **[review]** [Blaze completion cues](../tests/client/cei-blaze-cues.txt): 50/50 real-client steps passed against the #1173 fixed engine. One enchantment-table sound at completion, one anvil sound after resuming a persisted 55 mB operation, neither repeats during subsequent ticks. The respective balances were 79 and 45 mB. Classic's configured headless restart scenario and completion/particle-vector unit tests passed; the twenty enchant particles still require configured Classic real-client observation. Forced visibility is unavailable in the existing particle API.
- **[review]** [Ghost-template cues](../tests/client/cei-template-cues.txt): 54/54 real-client steps passed against the #1173 fixed engine. The invalid stick produces one Create denial sound, a valid diamond pickaxe produces one item-frame add sound without consumption, and clearing the template via the native dialog produces one remove sound. The empty template persists across restart; exact released ghost-overlay rendering remains open.

- **[review]** Place the enchanter facing each horizontal direction. Apply an ordinary XP block and a cake slice, expect 27 mB ordinary and 250 mB special in separate tanks, and restart. Compare cage shape, blaze hat, facing, fuel effects and tank goggles with the Fabric release. Headless fuel quantities, source heat states, partial fill/full refusal and creative cake cycling are verified; renderer, sound and enchanting behavior remain pending.

- **[review]** Connect a pump to the bottom of the enchanter, fill the ordinary tank and reverse the pump to empty both tanks. The special tank cannot accept piped XP but can be extracted as ordinary XP; water and top-face connection must not fill an ordinary machine. Fresh/restart scenario verifies the 4350 mB total and heat transitions. Check bottom pipe fitting, fluid appearance and goggles in the stock client. Headless creative cycling and reload verify the live two-creative-handler behavior and finite normal tank after seething reload; compare tank goggles and piping visuals in the client.

- **[review]** With ordinary XP and the Blaze Enchanter facing west, select level 30 using the settings plate, insert an unenchanted diamond pickaxe and retrieve the result into an empty hand. Use a pickaxe as the non-consuming ghost sample, insert a blank enchanting template from a stack of two, and inspect the filled template's stored enchantments and glint. Headless seeded scenario verifies the Efficiency IV result, exact 321 mB debit, paused operation across restart, retrieval, ghost sample, template persistence and held-item drop. Check actual interaction hit area, dialog, item rendering, animation, sounds and tooltip; the original Create scroll UI remains pending. Effective tag/cap reload, refusal of an ineligible sword and frozen result across two restarts pass in [registry scenario](../tests/scenarios/cei-modern-registry.txt).

- **[review]** Fuel the Blaze Enchanter with special XP and put a solid roof above it. Select level 60, insert a blank pickaxe, and compare the seething appearance, curse indication, animation, sound and over-level enchantment tooltip with Fabric 2.5.4. Headless seed 7 yields Efficiency VI, Unbreaking IV and Curse of Vanishing with a 2157 mB special debit, ordinary tank untouched, and persisted result. The earlier empty-hand retrieval rejection (#1261) is covered by the separate regression below; check the super template's presentation and covered processing in the actual client.
- **[review]** [Rod-assisted exposed lightning](../tests/client/cei-machine-lightning.txt) passed 84/84 real-client checks, with frozen cost across restart, actual thunder and completion sounds, XP-block conversion, exact special debit (2157/72 mB), unchanged ordinary fuel and no penalty curse. [Headless scenario](../tests/scenarios/cei-machine-lightning.txt) also verifies Classic's 1160 mB cost. Three inspected screenshots show the charged XP block and the floating marked output, but missing machine cages and adjacent floor faces remain #1387/#1472. Final integrated acceptance remains pending #1264.
- **[review]** [Unredirected lightning](../tests/client/cei-machine-lightning-failure.txt) passed 72/72 real-client checks on the #1808 preview: normal-timer survival insertion, exact pending cost, thunder, replacement with the released 42-quad regular lit burner, no unpaid output or machine loot, and persistence after restart. All three frames inspected. The pre-strike cage and floor still have the #1387/#1472 defects. [Headless Enchanter](../tests/scenarios/cei-machine-lightning-failure.txt) and [Forger/Classic](../tests/scenarios/cei-machine-lightning-failure-forger-classic.txt) verify ordinary lightning damage to the dropped items. The [interrupted publication](../tests/scenarios/cei-machine-lightning-publication-crash.txt) recovery preserved exactly one original unpaid input in a separate same-world recovery run; the single-command Windows abort test remains #1902.
- **[review]** [Multi-enchantment retrieval](../tests/client/cei-multi-enchantment-retrieval.txt) passed 99/99 actual-client checks on the #1853 preview with player saving enabled. Applied Efficiency VI/Unbreaking IV/Marker 101 and stored Efficiency VI/Mending I/Marker 102 transfer into the empty hand and persist through separate restarts, with no held machine duplicates. Three frames inspected; glinting outputs are visible, while machine geometry and floor defects remain #1387/#1472. Final integrated acceptance remains pending #1264.

## CEI Blaze Forger (issue #69; pending manual execution)

- **[auto]** Generic external Mechanical Arm selection (#629): [real-client scenario](../tests/client/create-addon-arm-points.txt) passed 105/105 on base `0d9c7a239`. The Additions burner remains deposit-only on repeated use; the CEI Enchanter cycles take/deposit/take; placement and reconnect after restart preserve the registered point identities and directions. Inspected action-bar feedback confirms deposit/take; resolved CEI model identity passes, but invisible geometry, dark arm parts and missing floor faces remain tracked by #1472. This is interaction acceptance, not visual parity.

- **[review]** Configure a Mechanical Arm to feed an Enchanter from a depot, then configure a second route to extract its completed book. Check the take/deposit point highlight, arm claw, item rendering and sounds. Repeat with a Forger in Apply mode using a filled template, pickaxe and XP nuggets; confirm output retains the pickaxe components and the arm leaves the machine empty. Headless scenarios cover the insufficient-fuel wait, restart, exact debit and extraction; real-client presentation and crash recovery remain pending. [Enchanter scenario](../tests/scenarios/cei-blaze-arm-automation.txt), [Forger scenario](../tests/scenarios/cei-forger-arm.txt)

- **[review]** Face the Forger west, choose Merge, insert two Efficiency IV diamond pickaxes and supply 100 mB ordinary XP. Observe the 200-tick operation, the Efficiency V output and 45 mB remaining. Retrieve it, choose Apply on the settings plate and repeat with an Efficiency IV pickaxe and filled Efficiency IV template. Choose Extract, insert an Efficiency VI pickaxe and blank ordinary template; expect the unenchanted pickaxe and a filled Efficiency V template, retrieved separately. Compare the settings plate, item display, operation animation, sounds, tooltip and glint with Fabric 2.5.4. The headless single-enchantment scenario passes these modes, pause/restart, component preservation, exact debit and output persistence. Multi-enchantment hand insertion is blocked by #913; automation and real client checks remain pending; covered special Apply is headless-verified. [Scenario](../tests/scenarios/cei-blaze-forger.txt) Effective registry reload, frozen in-flight cost, changed caps and curse membership, and restart are headless-verified in [registry scenario](../tests/scenarios/cei-forger-registry.txt); visual acceptance remains pending.

- **[review]** Pipe ordinary XP into the Forger from below, then reverse to extract both tanks. Check bottom fittings, goggles and fluid rendering; headless verifies exact 4350 mB conservation, restart, and water/top rejection. [Scenario](../tests/scenarios/cei-forger-pipes.txt)

- **[review]** With the Forger covered by a solid roof, select Apply, insert a damaged Efficiency V pickaxe with a prior-work cost of three, and insert a super template containing Efficiency V. Supply 72 mB special XP and verify the operation pauses at 71 mB, resumes after restart, then produces Efficiency VI with repair cost seven while leaving ordinary XP unchanged. Restart again and retrieve the saved output. The headless scenario verifies exact debit, component preservation and two restarts; compare the seething model, super-template glint, repair tooltip and processing feedback in the stock client. [Scenario](../tests/scenarios/cei-forger-super-covered.txt)

## CEI Classic Blaze Enchanter (issue #69; pending manual execution)

- **[review]** Start with the default config and check that a placed Classic Enchanter refuses fuel and filter interaction. Restart with `config/create-enchantment-industry/classic.json` containing `{"classicBlazeEnchanter":true}`. Set a filled Efficiency IV template on the ghost filter, insert an unenchanted diamond pickaxe, and verify that the template is not consumed. Supply 301 mB ordinary XP, pause and restart below 300 mB, refill, and retrieve the result with 1 mB left. Repeat with belt input and arm output, checking arm selection, held-item rendering, ghost filter, cage/heat models, goggles, sound and particles against the released Fabric client. Headless scenarios pass the enabled and disabled interactions, belt admission, extraction refusal before completion and restart. Exposed lightning now has headless rod-assisted and unredirected scenario evidence; Classic-specific real-client presentation is still unverified. [Manual scenario](../tests/scenarios/cei-classic-enchanter.txt), [Transport scenario](../tests/scenarios/cei-classic-enchanter-transport.txt), [Default-off scenario](../tests/scenarios/cei-classic-enchanter-disabled.txt).
- **[review]** Block both adjacent depots, finish an enchantment, and restart; the output remains inside without a loose item. Clear one depot and expect one marked result. Place a powered pulling funnel above with a chest behind it and an empty adjacent depot; the completed item must remain inside until the funnel is unpowered, then enter only the chest. Compare transfer animations and funnel orientation with the release. [Automatic output scenario](../tests/scenarios/cei-classic-enchanter-output.txt).
- **[review]** Fuel by hand with ordinary experience blocks and a super-experience cake slice; check heat, consumption, partial fill, full rejection and creative cake cycling. Pump from below, reverse extraction, reject water and top insertion. For covered super enchanting with curse probability 1.0, test the frozen 1160 mB cost and Efficiency V to IV downgrade across restart. Compare fluid fittings, heat, ghost template, sound, particles and curse feedback with the original client. [Fuel](../tests/scenarios/cei-classic-fuel.txt), [Pipes](../tests/scenarios/cei-classic-pipes.txt), [Covered super](../tests/scenarios/cei-classic-super-covered.txt).
- **[review]** Enable Classic with the [nondefault configuration](../tests/fixtures/cei-classic-enchanter/classic-nondefault.json). Headless fresh/restart scenarios verified 6000 mB capacity, 6350 mB exact reverse extraction and the doubled 600 mB ordinary enchanting cost, preserving the marked output. Compare goggles capacity/fuel readout and heat/processing feedback with the release in the actual client. [Capacity](../tests/scenarios/cei-classic-capacity.txt), [Settings](../tests/scenarios/cei-classic-settings.txt).
- **[review]** With the [registry fixture](../tests/fixtures/cei-forger-registry), check that a level IV template cannot admit a pickaxe when Efficiency is capped at III, but the level III template admits it for 290 mB. Disable the datapack during a paused operation, restart, refill and verify the frozen result. The headless [registry scenario](../tests/scenarios/cei-classic-registry.txt) passes; actual client filter feedback and display remain unverified.

## Durable complex native placement (issue #1986)

- **[auto]** [Real-client scenario](../tests/client/host-playerless-placement-plan.txt) passed 66/66 steps. The actual Java client initiated four placement plans through chat; the server verified exact source debit, passive replacement, both door halves and both named container payloads. Real input opened the barrel and shulker inventories; the client observed seven diamonds in slot 5 of each. All three captures were inspected: the complete door, closed barrel and shulker box beside the replacement stone, and both inventory screens titled `Durable Payload`. No renderer/reload errors. The [complex crash scenario](../tests/scenarios/host-playerless-placement-plan.txt) passed six forced terminations across commit and repeated retirement recovery; the [legacy scenario](../tests/scenarios/host-playerless-placement-journal.txt) also passed all three crash boundaries. Evidence: W9 `cache/w9-1986-evidence/client-03.json`, `client-03-server.log`, `server-plan-01.log`, `server-legacy-01.log` and `03-*.png`. Tested server SHA-256 `1E138039A5A8F7C06480946FEFA4496755BD30321FDD78596534065B4A107843`, fixture MMC `67B33E9D792763448B44A3909DF44C243AE49E029A0CC57167DFD66FEE7A1089`, harness `617BB04CDD84D5525D93228CF7C3DDCBD2231F9250FF53C6B0A30A152DA1553E`. These are the tested pre-rebase artifacts; arbitrary placement callbacks and other unsupported plans still fail closed. Refined Storage Constructor consumption belongs to #46.

## Generic food, block-item defaults and stuck movement (#266)

- [ ] **[auto]** Load the host-food-defaults-stuck fixture in a test world and join Java 26.3. Place its fuel block, right-click with full hunger, and expect no change. Deplete hunger and right-click once with an empty hand; expect three food points, 1.8 saturation points (clamped to the new food level), a single cake-slice statistic, and the health/hunger HUD to update immediately. Reconnect and check the saved values. The fixture intentionally does not advance a block's bites; the consuming mod owns that logic.
- [ ] **[review]** Give yourself the fixture fuel block and a plain fixture block. Place each and give yourself another fuel block, then insert the fuel block into a furnace with raw iron. Expect the fuel block to burn for 57,600 ticks, the plain block and ordinary paper to remain non-fuel, and both block-item identities/models to remain correct. Restart during burning; expect the remaining burn time to resume.
- [ ] **[review]** Run the fixture movement command beside the probe pig in its clear test volume. Expect the native move to scale once by the specified X/Y/Z vector and a second move to be unscaled. When W1 integrates the host API with the actual wire block, walk into and out of it in survival and compare client movement, damage, fall reset and creative-flight immunity with the original release. Native server movement validation alone does not establish player-side client prediction or rendering parity.
\n

## Create Portable Fluid Interface (448729339)

- **[review]** Craft two interfaces. Glue a Fluid Tank and one interface to a mechanical bearing. Place the second interface facing the mounted one with one air block between them, then connect a filled stationary tank to the back through a pump. Place a comparator beside the stationary interface with its input facing the interface. Start the bearing and pump. Expect both heads to extend, both middle collars to light up, and the comparator to read 15.
- **[review]** Power the stationary interface and expect the heads to retract, the comparator to read zero and fluid movement to stop. Remove the signal and let the mounted tank fill. Restart with the assembly still running, reverse the pump, then cycle the dock signal. Expect the same fluid to return to the stationary tank.
- **[review]** Disassemble the bearing and expect the dock signal to fall and both interfaces to remain visible in their retracted positions. Compare extension alignment for horizontal and vertical orientations. The headless scenario checks the two powered models, recipe, loot, comparator, exact 1,000 mB transfer and restart. [Scenario](../tests/scenarios/create-portable-fluid-transfer.txt)

## Create train fluid docks (57782b875)

- **[review]** Glue a Fluid Tank and Portable Fluid Interface to a freight car. Put a facing interface beside each of two stations and pipe the first to a tank with one bucket of water. Drive slowly into the first dock and stop. Expect the couplers to extend, the stationary comparator to read 15, and the source tank to empty.
- **[review]** Drive to the second station. Expect the first couplers to retract as you depart and the second pair to meet when you stop. Restart with the train docked, then run the receiving pump and cycle the dock signal. Expect one bucket in the receiver and an empty tank when you disassemble the carriage. [Scenario](../tests/scenarios/create-train-portable-fluids.txt)

## Create Portable Storage Interface (19dab08e1)

- **[review]** Face two interfaces at each other with one air block between them. Mount a barrel and one interface on a bearing. Feed seven named ingots through a hopper above the stationary interface while the lower hopper is locked. Expect the collars to light and the source hopper to empty when the dock is unpowered. Restart, unlock the lower hopper and cycle the dock signal. Expect all seven named ingots in the receiver and an empty mounted barrel. [Scenario](../tests/scenarios/create-portable-storage-transfer.txt)
- **[review]** Mount a Depot containing two named ingots and add five matching ingots through a Smart Chute. Expect one seven-item stack rendered on the moving Depot and no loose ingots. Restart and extract through the lower Smart Chute. Expect the display to disappear and all seven named ingots in the receiver. [Scenario](../tests/scenarios/create-portable-storage-chutes.txt)
- **[review]** Load a train chest through a dock, drive to a second station, and restart before unloading. Expect the dock at the first station to retract as you depart. Connect at the second station and expect the original count and names in the receiver, with an empty chest when disassembling. [Scenario](../tests/scenarios/create-train-portable-storage.txt)
- **[review]** Mount eleven barrels on one contraption and put two named diamonds in the last slot of the eleventh barrel. After a restart, connect a Portable Storage Interface with a hopper below it. Expect both diamonds in the hopper's receiver with their name intact, then disassemble and confirm the barrel is empty. [Scenario](../tests/scenarios/create-portable-storage-large.txt)

## Create Sequenced Gearshift (1987c88fe)

- **[review]** Craft a Sequenced Gearshift from a Brass Casing, Cogwheel and Electron Tube. Place it between a drive and a mechanical bearing. Pulse redstone and expect a 90-degree turn, an illuminated first step, and an input shaft that keeps spinning when the output stops. Repeat with the shaft vertical and use a Wrench to check the housing and both shafts turn together.
- **[review]** Right-click the gearshift and set Delay, Await Redstone Pulse, then Move by Distance with the reverse ×2 speed. Save. Hold the first pulse through the delay and expect the machine to wait at step two with comparator output 2. Release and pulse again. Expect a reverse move by the entered distance and comparator output 3 until power falls. Reopen the editor and expect the saved settings. [Scenario](../tests/scenarios/create-sequenced-gearshift.txt)
- **[review]** Lower a rope-pulley platform by five blocks and restart partway through. Expect it to finish at the programmed distance. Run the five-block sequence on a gantry with extra shaft ahead. Expect it to stop with shaft still ahead. [Scenario](../tests/scenarios/create-sequenced-gearshift-travel.txt)

## Create Contraption Controls (1bf1ea7b4)

- **[review]** Place Contraption Controls alongside a mounted drill. Right-click the recessed filter slot while holding a drill item and expect its preview to appear without taking the item. Press the console button and expect it to depress, return and switch indicators. Repeat with a redstone edge.
- **[review]** Assemble a bearing carrying the disabled console. Restart, aim at the console and press Use. Expect the indicator to switch while the console is moving. Stop the bearing and confirm the console keeps the filter and enabled state after disassembly. [Scenario](../tests/scenarios/create-contraption-controls.txt)
- **[review]** Drive identical piston drills into separate wooden blocks with their console enabled and disabled. Expect the disabled drill to leave its block intact and the enabled drill to break its block before continuing. [Scenario](../tests/scenarios/create-contraption-controls-drill.txt)

## Create and Railways train relocation (#3128)

- **[review]** With two players watching a stationary train, use a wrench on a carriage. Aim at a dead end, then at track with room for every wheel. Only the selecting player should see the blocked and green previews. Confirm the lines have a visible texture and disappear on cancellation or placement. Check that the short track refuses the move. Park at a station, restart, disassemble and check that the barrel still contains five iron ingots. The [Java scenario](../tests/client/railways-train-relocation.txt) stopped at the blocked preview before the texture packaging fix. Both preview packets and the packaged texture passed headless checks afterward.

## Create train door filters (09fc9bf6a)

- **[review]** Assemble a two-carriage train with the same door on each carriage and a Contraption Controls console filtered to that door on the first carriage. Dock at a station set to open all doors and expect both doors to open. Press the console once and expect both sets of doors to close and the indicator to switch. Restart while still docked, confirm both doors stay closed, then press again and expect both doors to reopen. [Scenario](../tests/scenarios/create-train-actor-controls.txt)

## Create elevator floor controls (558e92b3e)

- **[review]** Mount Contraption Controls on an elevator with two named stops. Aim at the console and press Use in the companion client. Expect the button to depress and a dialog with each floor's short name and full name in its tooltip. Choose the upper floor and expect the cabin to move to it. Restart during travel and expect the cabin to finish the trip and light that floor's arrival lamp. [Scenario](../tests/scenarios/create-elevator-floor-controls.txt)

## Create live elevator contacts (abbaaeb9d9)

- **[review]** Assemble a two-stop elevator and restart the server. In Survival, place a Redstone Contact between the two stops with the same facing. Expect it to become an Elevator Contact and appear between the other two stops in the onboard selector. Select it and expect the cabin to stop level with the contact and its redstone output to light.
- **[review]** With the cabin at another stop, have one player open the selector while a second player breaks the added contact. Expect selecting the removed floor to leave the destination alone. Reopen the selector and expect it to list only the original stops. Reinstall the contact by rotating a differently oriented Redstone Contact into the column with a Wrench. Expect the floor to reappear, then disappear again if you rotate it out. [Scenario](../tests/scenarios/create-elevator-floor-controls.txt)

## Quark elytra indicator (issue #2092)

- **[auto]** [Java 26.3 elytra indicator](../tests/client/quark/elytra-indicator.txt)
  passed 36/36 steps using the Quark 4.1-489 asset jar. The captures match the
  original atlas pixels with zero, partial and full armor and after restart.
  At full armor the wings sit one slot to the left of the armor row. The sprite
  disappears when the equipped elytra reaches one remaining durability.
- Tested Quark MMC SHA-256 `DE5C0CCC50B468699FA2738875D6BC1D418F025D3E4353F6FDE1C9A9254786FF`,
  server `E36B7FD346BF57CD64ED63BDF991BE9F7A0B5918A6045C2F6F3ACB7E179231C1`,
  and report `021DCA77CA2B04906CB02DF2A01B82D2A317BE5940D08B1F23A50724EB6AA29B`.
  The report and captures are under `cache/sol-quark-elytra-indicator-client-04`
  in the Sol Quark worktree.

## Quark double door opening (issue #2092)

- **[auto]** The [Java 26.3 scenario](../tests/client/quark/double-doors.txt)
  passed 35/35 steps in survival. The player clicked the upper half of one oak
  door and both doors opened. Both stayed open after restart. Clicking the
  middle of three stacked gates opened the middle and bottom gates, preserving
  the closed top gate. The client observed both opening sounds. Captures show
  the open doors and the two open gates.
- Tested Quark MMC SHA-256 `50C081A1C3C8D04093BC7095E9E4547704A95592D5158D214016FCAD5BF6A710`,
  server `8C9D754CEA2E215184ADEA7A1A786C44775F2ED33669580964A5881217FEB583`,
  and report `A0F3D60D2EB45DD3C8F6FC7954DA296F5A5F06C25C8DF39A46D47842B25D27AB`.
  The report and captures are under `cache/sol-quark-double-doors-client-05`
  in the Sol Quark worktree.

## Quark Back key (issue #2092)

- **[auto]** [Java 26.3 Back key](../tests/client/quark/back-key.txt) passed 26/26 steps.
  Mouse button 5 closed the survival inventory. After rebinding to F9, the key
  closed the pause screen and still closed the inventory after a server restart
  and reconnect. The scenario checked the actual screen class after every press.
- Tested Quark MMC SHA-256
  `0142AE7C6B421D1BE6B706C3CA2EC8AF310C3EBC0141108464A822918236D97A`
  and report `4761FB2698F0B4DCBAFD1176431B7A7D62BD33536DFB37151A58CCA07827D713`.
  The report is under `cache/sol-quark-back-key-client-01` in the Sol Quark worktree.

## Create Additions servo wrench orientation

- **[review]** In Survival, use a wrench on each of the six servo face orientations. Confirm the facing advances according to the clicked face and the roll value cycles through four positions; restart and confirm each saved orientation remains. [Scenario](../tests/client/createaddition-servo-wrench.txt)

## Quark stone, crystal and wood catalog (issue #2092)

- **[auto]** The [Myalite and Corundum survival scenario](../tests/scenarios/quark-stone-crystal-catalog.txt)
  checked placement, pickaxe loot, cluster support and saved states. The [Java 26.3 scenario](../tests/client/quark/stone-crystal-catalog.txt)
  passed 64/64 steps. Both captures show the tinted Myalite stair and wall, Corundum sheets and the wall-mounted cluster.
  The archive SHA-256 was `0FEDD6E05BA7FCF92335294A9B679E5836FE7BE1882B3B03154124688ECA69E8`.
  The report SHA-256 was `F7F5D4F68335324A8779C8F024121235E3F931D89125CD2BD562FC6733F6040F`.
- **[auto]** The [wood survival scenario](../tests/scenarios/quark-wood-plank-catalog.txt)
  checked recipe availability, placement and persistence for all 21 Ashen, Azalea and Trumpet blocks.
  Representative axe drops, the saved waterlogged ladder and support loss passed. The
  [opt-out scenario](../tests/scenarios/quark-wood-catalog-disabled.txt) verified that removing the
  woodset and variant modules leaves independent content available. Archive SHA-256
  `B31B05912F31999D6B5433A7B5D5E803B77B99A5B0AF7CE59B435A380C4140BA`.
- **[auto]** The [Java 26.3 wood plank scenario](../tests/client/quark/wood-plank-catalog.txt)
  passed 67/67 steps. It checked the original baked models and bounded displays for the planks, slabs and
  stairs before and after restart. The report SHA-256 was
  `C279045757D7375F82EA1A477CE0D95CCC0D4D7A42B7F5DC97B05FE44D7AFFC5`.
- **[auto]** The [Java 26.3 wood decor scenario](../tests/client/quark/woodset-decor.txt)
  passed 53/53 steps before and after restart, including a survival client climbing the Ashen ladder.
  The inspected captures show the white Ashen, green Azalea and reddish-brown Trumpet ladders and bookshelves.
  The report SHA-256 was `2FBB136BDBA5E063DB18A58270397F98CD941451916E8265C40BC905F546CFA1`.
- Both used server SHA-256 `1AEDCBE86A9CA68260EAE45A38B496BA5F5ABEE12C5D634C6038356171B80BA9`.
  Report files are in `cache/sol-quark-reference/verified-logs` in the Sol Quark worktree.

## Quark Oretoise (issue #2092)

- **[auto]** The [Java 26.3 client scenario](../tests/client/quark-toretoise.txt) passed all 38 steps with Quark 4.1-490 client assets. A survival Silk Touch attack dropped deepslate redstone ore and played the harvest sound. The client measured a 2-wide shell shrinking from 1.4 to 1 block high and keeping that height after restart. The custom renderer loaded without render errors.
- **[manual]** Lure a wild Oretoise with glow berries, harvest its shell and feed it until ore returns. Check the overlay follows the body as it walks, turns and stomps. Compare the five ore textures, leg timing, particles and sound mix against 4.1-490.

## Quark Wraith and Soul Bead (issue #2092)

- **[auto]** The [Java 26.3 scenario](../tests/client/quark-wraith.txt) passed 24 steps. It checked the Wraith's translucent body and arms, absent shadow, hitbox, mycelium particles and the bead's dust and falling dust.
- **[auto]** [Combat](../tests/scenarios/quark-wraith.txt) checked fire immunity, neutrality, retaliation, Slowness II, loot and pig sounds before and after a restart. The single-voice fixture cannot distinguish restoring the voice from choosing it again. The [bead scenario](../tests/scenarios/quark-soul-bead.txt) covered a dimension without a target, survival and Creative use in the Nether, a restart and expiry.
- **[manual]** Compare the Wraith's swaying and borrowed voice pitch against 4.1-490. Use a Soul Bead near a fortress, then follow its rising spiral. Record the drift, particle density and sound falloff in both games. The probes identify particles, sounds and model parts but cannot judge how the movement looks or the voices blend during play.

## Quark Forgotten (issue #2092)

- **[auto]** The [Java 26.3 scenario](../tests/client/quark-forgotten.txt) passed all 33 steps. It checked the 0.7 by 2.4 hitbox, clothing, emissive eyes, hat, bow and sword displays, then switched to the sword with a blinded survival target and back to the bow after losing the target.
- **[auto]** The [server scenario](../tests/scenarios/quark-forgotten.txt) forced replacement below the height threshold, left a skeleton at Y=0 unchanged and checked a real hit from a blinding arrow. It verified both enchanted weapons, the hat's +1 luck and +2 reach bonuses, equipment and displays after restart, player kill drops and display cleanup.
- **[manual]** Compare a moving Forgotten against Quark 4.1-490 from the side. Record an arrow hit, the weapon changing hands and the sheathed item moving with the torso. Compare the rune glint and the dropped hat on a player. The worn player model still uses the leather carrier.

## Quark Stoneling (issue #2092)

- **[auto]** The [Java 26.3 survival scenario](../tests/client/quark-stoneling.txt) passed all 55 steps with player saves enabled. The player targeted the wild mob, consumed one Glow Shroom to tame it, heard the purr, changed its skin to granite and handed over five gold blocks. One display held all five both before and after restart. The [server scenario](../tests/scenarios/quark-stoneling.txt) also checked named stack exchanges, death drops and Heart of Diamond construction. The [wild encounter](../tests/scenarios/quark-stoneling-wary.txt) checked attraction, sneaking and escape.
- **[manual]** Compare the lichen layer, arm motion and rotating treasure against Quark 4.1-490 while following a walking Stoneling. Capture the item crossing a chunk boundary and after rejoining.

## Quark beach crabs (issue #2092)

- **[auto]** The [Java 26.3 client scenario](../tests/client/quark-crab.txt) passed all 47 steps. A green crab rendered with 13 visible parts and a 0.9 by 0.5 hitbox. Playing a disc started the dance with moving claws, sand particles and sound. Ejecting it restored the idle pose. A survival player caught the crab and the bucket kept variant 5. Both this and the Stoneling fixture use `save-player-data=true` for durable inventory exchanges.
- **[auto]** The [beach](../tests/scenarios/quark-crab-beach.txt), [breeding](../tests/scenarios/quark-crab-breeding.txt), [bucket](../tests/scenarios/quark-crab-bucket.txt) and [storm](../tests/scenarios/quark-crab-storm.txt) scenarios covered natural spawns, a juvenile from two adult crabs, a named crab with disabled spikes, lightning growth, mounting, cooldown and restart.
- **[manual]** Compare the mold overlay and sideways walk with 4.1-490 on red, blue and green crabs. Record a juvenile and an adult by a jukebox, then a rider mounting and dismounting a lightning-grown crab on uneven ground.

## Quark crab items (issue #2092)

- **[auto]** The [survival scenario](../tests/scenarios/quark-crab-items.txt) cooked legs in a furnace,
  smoker and campfire. The outputs survived restart, and eating raw and cooked legs raised the player's
  food level from 6 to 7 to 15.
- **[auto]** The [Java 26.3 scenario](../tests/client/quark/crab-items.txt) passed 52/52 steps.
  It verified the raw leg and shell tooltips, cooked the leg and reopened the furnace after restart.
  The captures show the release's red raw leg, shell and brown cooked leg in the corresponding slots.
  The server SHA-256 was `1AEDCBE86A9CA68260EAE45A38B496BA5F5ABEE12C5D634C6038356171B80BA9`,
  the archive SHA-256 was `169664A26C98EC907838E0E489291EFC1276817B1BDC4A0B010C1DB8F422577F` and
  the report SHA-256 was `69C28F21D4D5B95BAE5A4323A090E4F19C55122592139A21911FC7C788E21A1C`.
  Evidence is under `cache/sol-quark-static-client-crab-items-02` in the Sol Quark worktree.
### Alex's Mobs and Alex's Caves guides

- **[auto]** [Both books](../tests/client/alex-guides.txt) passed all 51 steps
  with the local 1.22.9 and 2.0.2 assets on Java 26.3. The captures show
  the release index order, Grizzly Bear text, Toxic Caves beside five hidden
  titles, and its Introduction. The client clicked the links, heard the
  opening and page turn and retained the book. Report SHA-256
  `f162ab5683dc794f6457077a97778f872c427448a77a23147686f09606fbde23`.
- **[review]** Compare the guide illustrations, entity previews, recipe widgets,
  original typography, translations and close sound. The dialogs currently
  provide English text and links. Full text requires the local release packs.
- **[review]** In the [juvenile escape check](../tests/client/alexs-mobs-juvenile-escape.txt),
  inspect the two groups before and after injury. All eight distance and
  species assertions passed in the combined client run. The four captures show
  dispersal, but the client still renders the vanilla carrier models.
- **[review]** Compare the [idle walking check](../tests/client/alexs-mobs-ranged-wander.txt)
  with Alex's Mobs 1.22.9. Watch the two rows without feeding or hurting
  them. The 26.3 run passed all 36 steps. Three roadrunners and four
  leafcutter ants moved at least 1.25 blocks in 540 ticks. Compare the
  paths and poses in the two captures. The check allows random idle time.

### Full-pack terrain carrier checks

- **[review]** Open the barrel in [the underground cabin](../tests/client/alexscaves-underground-cabin.txt), take paper and an Abyssal Chasm tablet, then solve three rounds at the table. Check the resulting Cave Codex names that biome. The [bot](../tests/scenarios/alexscaves-underground-cabins.txt) verifies the successful outcome and research after restart. The [client check](../tests/client/alexscaves-spelunkery-table.txt) covers the screen, sounds and interrupted translation.
- **[review]** Run `tests/client/alexscaves-cave-codex.txt` with the Alex's Caves 2.0.2 assets. Check that the used hand swings and the action bar names the unlocked page. Secrets should be light purple and the completion notice red. Java 26.3 passed 65/65 checks with player saves enabled, including the twelve biome tints, pickup sound and retained final codex. Compare the three `codex-*` captures with the release and check the four-second cycle on an unassigned tablet.
- **[review]** Run `tests/client/alexscaves-limestone-overlay.txt` with the 32 compatible BUJA archives and local Create and Alex's Caves release JARs. Compare the north-facing chiseled limestone texture and lighting with the same block in the original release. The official 26.3 companion client matched one visible fallback display, zero after removal, and one after replacement. The full construction palette screenshot showed the textured cube beside amber and underweed. The pack-wide diagnostics step still reports missing model references.
- **[review]** Compare the Nuclear Siren's volume ramp and expanding sonar rings against Alex's Caves 2.0.2. Power a siren with redstone, then remove power while a nearby Nuclear Furnace has at least 600 waste. The alarm should continue until waste drops below 600. The Java client scenarios verify loop start and stop, powered reload, sonar presence and cleanup. Survival scenarios cover comparator output and persisted furnace tracking.
- **[review]** Build the Nuclear Furnace and run a blasting cycle beside a filled waste output. `tests/client/alexscaves-nuclear-furnace.txt` verifies assembly and item withdrawal in the stock container. The release screen's heat and waste gauges and active furnace presentation still need a client comparison.
- **[review]** Place Acid and Purple Soda in separate basins, then bring water into contact with each. Check the green and purple liquid surfaces and the resulting mud and blue rock candy. The Java client joined and loaded the pack, but its fluid-model assertion returned `BAD_REQUEST`. The survival scenario verified both products through restart.

## Native mob daylight and ordinary fire

- **[review]** In a Java 26.3 client with the private 3.33 port, place a Koboleton beside an ordinary skeleton under open noon sky. Expect the vanilla skeleton to ignite while the Koboleton remains unlit. Put ordinary fire at the Koboleton's feet and expect its flame overlay to appear. Capture both states from the same camera angle.
- The isolated client scenario passed 27 checks. Inspected frames show the original Koboleton rig without flames at noon and its flame overlay after fire contact.

### Refined Storage Monitor readout (#46)

- **[auto]** [Monitor front-face interaction](../tests/client/refinedstorage/storage-monitor-attack.txt) checks the active water and lava sprites on a 26.3 client, the quantity after taking one bucket, an empty fluid filter's zero count and removal when the controller is disconnected. The [fluid display scenario](../tests/scenarios/refinedstorage-storage-monitor-fluid-display.txt) checks fractional buckets and restart. Compare the size, tint and label alignment of the `storage-monitor-water` and `storage-monitor-lava` captures with Fabric 3.2.1.

- **[review]** Set a north-facing Storage Monitor to diamonds with 1,264 in connected storage. Check that the diamond and count face outward, the count changes to 1,372 when stock changes, and both disappear when disconnected. Capture the readout before and after the stock change. The server scenario verified the two display entities, live text, restart, and disconnect. The combined client run reached the Monitor after passing the Manager and Builder checks. Its display probe used the owning cell before the display anchor moved there, so the corrected client readout remains unverified.

### Refined Storage Interface (#46)

- **[auto]** `tests/client/refinedstorage/interface.txt` checks both active states and the Machine Casing model, cursor samples, a stock withdrawal and automatic refill in Survival.
- **[review]** The six-row menu uses standard slots and quantity buttons. Compare request amounts, fluid controls and transfer feedback with the Fabric 3.2.1 screen. Its custom quantity editor and per-slot status indicators still need a visual match.

### Sophisticated Backpacks workstation results

- **[review]** With Simple Storage Network installed, craft an Inventory Remote in the backpack's Crafting Upgrade. The result should follow the pointer until placed in the chosen player slot. Take two pairs of slabs with the Stonecutter Upgrade and check that they stack on the cursor. The [crafting](../tests/scenarios/sophisticated-backpacks-crafting-choice.txt) and [workstation](../tests/scenarios/sophisticated-backpacks-workstation-results.txt) server checks verify the transfers. Client prediction and the visible cursor still need checking.

### Sophisticated Storage barrel upgrade row (#2091)

- **[review]** Install a Crafting Upgrade in a barrel, open its upgrade menu and place two planks vertically in the right column. Take four sticks onto the cursor. Enable refill and repeat with spare planks in the barrel, then shift-click the result into storage. Check that each click updates the visible grid and that the sticks stay in the chosen destination after reconnecting. The [server check](../tests/scenarios/sophisticated-storage-crafting.txt) covers both transfers and crash recovery.

- **[review]** Put a Filter Upgrade in a barrel and use the Storage Tool in Upgrades Display mode on the front. Verify that the installed upgrade appears along the bottom edge, persists after restart, and disappears after toggling it off. The survival scenario verified the saved setting and display entity after restart. Both Java runs stopped in the installation setup before reaching the toggle. The client fixture now starts with an installed upgrade so the readout can be checked independently.

## Polymorph selected recipe (issue #63)

- **[review]** With the companion, put two stone in a crafting table with the `polymorph-fixtures/conflicts` datapack and open the recipe button. The stone button tile has a 1px white outline. Choose emerald, reopen the chooser: the emerald tile is outlined and no other tile is. On a stock client the dialog shows `(selected)` after the same recipe. Capture a screenshot of both chooser states.
- **[review]** With the companion, put one plank in the crafting table (a single matching recipe): no recipe button appears above the result. Put two stone in: the button appears within a moment. Empty the grid: it disappears. Capture a screenshot of the plank and stone states.

## Create goggles in the Curios head slot

- **[review]** With Create, Curios and the companion, wear Engineer's Goggles in the Curios head slot with an empty helmet slot and look at a kinetic machine. The goggle overlay appears with the goggles icon, as with goggles in the helmet slot. Take them off: the overlay disappears. Capture a screenshot of the overlay.

## Easy Villagers

- **[auto]** [Merchant](../tests/client/easy-villagers-merchant.txt) and [stations](../tests/client/easy-villagers-stations.txt) passed together on Java 26.3 with the companion and the optional 1.1.49 screen art. They check the rebound pickup key, celebration sounds, trades across restarts, reroll controls, recipe cycling, inventory and equipment slots, and render errors.
- **[auto]** [Converter](../tests/client/easy-villagers-converter.txt) and merchant probes compare live 26.3 client entities with the 1.1.49+26.4 renderer and timer code. The merchant keeps its head and body aligned for 20 client ticks. The converter faces its two residents toward one another at 0.4 scale. It shows a zombie villager at tick 60, plays the cure cue at 120 without vanilla conversion shake, and restores the villager with the completion sound at 6120. The test skips the idle part of the cure. The reference is decompiled release code, without a second running NeoForge client.
- **[auto]** [Creative](../tests/client/easy-villagers-creative.txt) checks the two villager entries in a pack containing only Easy Villagers. It selects the baby with inventory clicks, checks its server component and verifies the released villager has negative age.
