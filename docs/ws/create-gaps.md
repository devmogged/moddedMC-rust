# Create survival gaps

Compared with Create 6.0.10 (`mc1.21.1-6.0.10`). The inventory uses `AllBlocks`, `AllItems`,
`AllPaletteBlocks`, `AllPaletteStoneTypes` and the release's generated blockstate and recipe IDs.
The port side uses the host's registered block and item IDs, the Create behavior modules and
the data files bundled in `create.mmc`.

Create registers 556 blocks and 73 standalone items. Of 643 released blockstate IDs,
91 remain outside the port. The package includes 1,564 recipe files and 551 block loot tables.
The release generates 1,884 recipe files and 640 block loot tables. A bundled file may still need
its runtime mechanic or an optional mod to run.

| Order | What a survival player hits |
| --- | --- |
| 1 | **Steam power.** Steam Engines form boilers, consume pumped water, and share capacity across shafts. The tested boilers restore their output and retain engine attachments across chunk loads and restart. Boiler gauges show the water and heat limits on exposed sides. Steam Whistles attach to the top or side of tanks, grow and retune, and sound on redstone with heat. Running engines and heated, powered whistles emit directional steam jets. Headless scenarios verify timing and delivery through restart, and the generated pack includes the release's 23 steam sprites from the local jar. Engine exhaust sounds are pooled per boiler face with a two-tick window and a four-outlet limit. The engine scenario checks playback packets after pressure builds and again after restart. The whistle keeps one positional loop while sounding, retunes the same emitter as the pipe grows, and stops on loss of power. The bot verified retuning, keyed stop and saved pitch after restart. The normal generated pack now includes the 24 events requested by the port, with 19 byte-identical OGGs and available subtitles from the local release JAR. The 26.3 client started one whistle loop across sustained power, started engine exhaust audio, and observed both directional steam jets. The bot whistle and engine restart scenarios passed. After the pack rendering fix, the 26.3 steam effects scenario passed all 59 steps, including strict render diagnostics. The captures show the brass whistle, rotating linkage, and active steam jets. The Powerhouse and Voice of an Angel award the player who placed the powered engine or whistle. The owner is saved before the award, and a powered cold whistle awards after its placer returns. The Steam advancement branch includes the release background and translations. Full Steam awards the tank placer when an 18-level boiler has enough water for full power. The bot scenario verifies that 128 mB/t falls short, 256 mB/t awards it after a restart, and the award survives the next restart. The isolated 26.3 client verified the same threshold and displayed the saved advancement after reconnect. In the dense restart scenario, the 26.3 client loaded both motors in a chunk with 72 tanks within 20 ticks, and the boiler recovered to 256 mB/t. The previous migration schedule failed the same motor check ([issue #1516](https://github.com/devmogged/moddedMC-rust/issues/1516)). The Pipe Organ awards the tank placer once twelve distinct pitches share its whistles. The real client extended the last duplicate after reconnect and showed the saved award. Other Create advancement triggers and the Goggles pitch overlay remain ([issue #30](https://github.com/devmogged/moddedMC-rust/issues/30)). |
| 2 | **Building and materials.** Full stone palettes, pillars, framed glass, solid windows, and 56 each of stone slabs, stairs and walls craft or stonecut and drop. Slabs merge, stairs form corners with vanilla stairs, and walls connect to stock blocks and respond to partial blocks overhead. All three waterlog and use their release material settings on the server. Stock-client sounds, wall overlay seams and frame timing remain under [issue #32](https://github.com/devmogged/moddedMC-rust/issues/32), [issue #37](https://github.com/devmogged/moddedMC-rust/issues/37) and [issue #38](https://github.com/devmogged/moddedMC-rust/issues/38). All 18 window and glass panes craft or stonecut, connect to stock panes and bars, waterlog, and move on contraptions. Their connected textures and stock-client seams are tracked in [issue #39](https://github.com/devmogged/moddedMC-rust/issues/39). Andesite, Brass and Copper Bars stonecut, connect to stock panes and bars, waterlog, and support sneak-wrench pickup and contraptions ([issue #40](https://github.com/devmogged/moddedMC-rust/issues/40)). All three metal ladder families stonecut, waterlog, hang from matching ladders, and support vertical placement assist and wrench use ([issue #42](https://github.com/devmogged/moddedMC-rust/issues/42)). Andesite, Brass and Copper Scaffolding stonecut, hang in midair, extend from a matching stack, waterlog, and support sneak-wrench pickup. The companion uses the same standing and descent rules as the server and stitches matching platform textures. Real-client verification is pending ([issue #56](https://github.com/devmogged/moddedMC-rust/issues/56)). All 48 copper shingle and tile blocks, slabs and stairs craft or stonecut, oxidize alongside vanilla copper, and support waxing, axe scraping, lightning and contraptions. Connected roof textures still need client rendering work ([issue #41](https://github.com/devmogged/moddedMC-rust/issues/41)). Train and Framed Glass Trapdoors craft, waterlog, respond to hand and redstone use, and support sneak-wrench pickup. Stationary Framed Glass Trapdoors use connected textures through the companion. Both trapdoors assemble into contraptions, leave source water behind, and reevaluate water when they land. Both materials toggle on contraptions, with display, collision and save state following the change. The client checklist covers the moving hit target ([issue #58](https://github.com/devmogged/moddedMC-rust/issues/58)). The five Sliding Doors craft and place, pair opposing hinges, respond to hand use, redstone and wind charges, and retain their state on restart. Mounted doors capture both halves, can be clicked in pairs and disassemble upright in their saved state. Tilted disassembly breaks the halves and drops one door item. The companion can target open door outlines that extend into neighboring cells. The released slide and fold panels animate on stationary doors and move with mounted doors. Train stations and elevator contacts open the selected mounted doors and keep their settings across restarts. The bot also verified an older elevator save and a paired stock landing door. The 26.3 client verified the five stationary door models and both folded panels after restart. It assembled a paired Andesite door on a bearing, opened it with ordinary input and saw both mounted panels after reconnect ([issue #66](https://github.com/devmogged/moddedMC-rust/issues/66)). All four encased cogwheel variants preserve meshing and expose either shaft end independently. The encased gear and its exposed shafts move with bearings and return after restart. Metal Girders, colored sails, Table Covers, Cardboard Blocks and Copycat Step, Panel and Bars remain. |
| 3 | **Item storage and control.** Funnels, Chutes, Tunnels, the Mechanical Arm, Threshold Switch and Smart Observer cover basic routing and sensing. Redstone Links carry analog strength between matching frequency pairs within 256 blocks, power the block they hang on, and keep their mode and frequencies across restart ([issue #64](https://github.com/devmogged/moddedMC-rust/issues/64)). Item Vaults, the Linked Controller and lectern controller, links on contraptions, Item Hatches, Factory Gauges, Redstone Requesters, Creative Crates, Toolboxes, analog levers and brass diodes remain. Attribute Filter creative-tab matching and special Arm targets sit behind these paths. |
| 4 | **Farm, belts and processing.** Stationary Drills, stationary and mounted Saws, moving Harvesters, and piston-mounted Ploughs cover tested jobs. Ploughs still need falling-block handling, the flying-anvil advancement and train-mounted actors ([issue #29](https://github.com/devmogged/moddedMC-rust/issues/29)). Smart Fluid Pipes can filter stationary fluid lines and retain the sample across restarts. Their multipart fittings remain. Mounted Deployers and more custom filling and sequenced recipes remain. Portable Storage Interfaces load and unload contraption inventories through vanilla hoppers and Create chutes across restart. Hoppers can extract from occupied slots beyond the old 256-slot dock window. Portable Fluid Interfaces load and unload bearing-mounted tanks and train carriages across restart. Belt slicing, dyes, stock-client slope transport, and full bulk blasting and smoking coverage remain. |
| 5 | **Packages, displays and notes.** Packagers and Repackagers, Frogports and Postboxes, Chain Conveyors, Stock Links and Stock Tickers, address filters and Shopping Lists remain. Display Links and Boards, Nixie Tubes, Clipboards, Placards, bells, and lectern controls remain. |
| 6 | **Equipment and tools.** A sneaking Wrench picks up every wrenchable Create block into the inventory, or removes it in Creative ([issue #65](https://github.com/devmogged/moddedMC-rust/issues/65)). A plain Wrench use rotates them the way IWrenchable and its overrides do. Wooden and Metal Brackets craft, attach to shafts, cogs and straight pipes, and come off with a Wrench. Bracketed fluid pipes hold their axis until the bracket is removed. The attachment persists on stationary blocks and on a moving bearing through restart. Plain Wrench uses swap regular and glass pipes, remove copper casing and rotate individual Item Vault members on vertical faces. The Deployer front pole switches between Use and Punch; the native Deployer client scenario verifies the hit and resulting mode. Rose Quartz Lamps, Gantry Shafts, contacts, bogeys and girders still need their own wrench behavior. Engineer's Goggles now craft and equip in the head slot; their worn model and tooltip overlay remain. Copper and Netherite Backtanks charge from a shaft above and retain air, names, and enchantments through recovery and restart. The real client placed, charged, and equipped a tank, and verified both Netherite smithing recipes. Survival bot checks cover pickaxe drops and sneak-wrench recovery. In the 26.3 client both worn tanks use the release armor textures and tank parts, including rotating cogs, the Netherite underlayer and enchantment glint after reconnect. The inventory air bar renders empty, half and full charges at widths 0, 7 and 13 pixels. Capacity works in the enchantment table, anvil, Librarian trades and both item stack codecs. A Capacity II tank charges to 1,500 air. The bot verified wrench recovery after restart, and the 26.3 client verified smithing, the Capacity tooltip and the scaled air bar after reconnect. The Potato Cannon uses the released recipe and loads projectile definitions from Create and add-on datapacks. Survival shots debit one ammo item and either wear the cannon or spend air from an equipped Backtank. The bots verified the seven-slot recipe after a restart, split shots, both-hand firing, planting, effects, and projectile restoration. A bot pair earned the different-projectile collision award, and only the shooter earned the player-hit award. Both awards survived restart. The 26.3 client also verified that killing a ghast earns the award, killing a cow does not, and the saved award loads into the advancement screen. The ancestor definitions let the client load the release layout. The other ancestors still need their gameplay criteria under [issue #30](https://github.com/devmogged/moddedMC-rust/issues/30). The 26.3 client verified the shot model, impact sound and particles, and the Backtank-powered bar. Both Create Crafts & Additions cake models remained attached after separate server restarts. Held recoil, the moving cog, the ammo indicator and tooltip, and the remaining combat parity checks are tracked in [issue #617](https://github.com/devmogged/moddedMC-rust/issues/617). Diving Gear and the diving HUD remain. Ponder, Extendo Grip, Cardboard armor and sword, Symmetry Wand, Tree Fertilizer, Nugget and Block of Experience, Builder's Tea and the other food items also remain. |
| 7 | **Schematics.** Schematic and Quill, Schematic editing and placement, Schematic Table and Schematicannon remain. Empty Schematics are available as an item. |
| 8 | **Contraptions and rail upgrades.** Pistons, bearings, pulleys, elevators, seats, assembled train driving, occupied signals and two-stop schedules work in the checked cases. Train Observers detect trains at bound track positions, power redstone, and match mounted item and fluid cargo. The filter and attachment survive restart. A marker shows the bound rail and clears on removal. Observers can watch a segment on a curve. Fluid Tank multiblocks retain fluid through movement and disassembly. Portable Fluid Interfaces have bidirectional pipe transfer, redstone gating and comparator output on the checked bearing. A train now carries fluid between two dock stations and unloads after restart. Rendering the moving liquid surface and Observer Display Link output remain. Double chests and trapped double chests move both inventories together. Upright rotation keeps the pair connected, and a sideways turn can leave two single chests. Mounted chest displays use Minecraft's single and double chest models. Opening chests while mounted remains. Cart Assemblers and minecart contraptions, station editing, schedule conditions and standing-player carrying remain. |

Sequenced Gearshifts craft and take a five-step program with angle, distance, delay, pulse
wait and end instructions. Their comparator reads the current step and holds the final
step while powered. The bot verified the default quarter-turn, signed piston movement,
five-block gantry and pulley travel, restart while waiting and restart during travel.
The two shaft halves render independently. Real-client menu and animation checks are pending.

Contraption Controls accept a non-consuming actor filter and switch their disabled state
with the button or a redstone edge. The filter, mounted actor state and indicator survive
restart and disassembly. A filtered mounted click restores the selected actor, and an
unfiltered, powered console prevents a mounted drill from cutting.
A matching door filter disables automatic doors across a train. A two-carriage bot scenario
checks both carriages close, stay disabled across restart and reopen when enabled.
Mounted elevator consoles open a floor list using the surveyed contacts and their saved names.
A player can select a floor and the platform resumes the call across restart. The scenario also
checks that a selection sent from outside the released interaction range leaves the call alone.
Matching Redstone Contacts placed on an assembled column become Elevator Contacts. Added stops
receive default names and enter the onboard selector. Removing a stop invalidates its pending
selector action. Matching contacts still join the column and receive a default name after
disassembly and a server restart. The deck and the original stops survive both restarts in the
scenario. Assembly surveys the whole column. Stops beyond the pulley's range get a name and
appear as unreachable. An onboard selection leaves the destination alone, and a redstone call
from an unreachable stop cannot move the cabin there. The original scroll selector and onboard
floor label remain.

Using an Elevator Contact opens the floor editor. Its short name, description and door
selector save together. The bot verified valid edits, stale and out-of-range rejection, and
restart persistence. The 26.3 client typed both names, scrolled the doors to East, confirmed,
and reopened the saved fields after restart in `tests/client/create-elevator-contact-editor.txt`.
The inspected restart capture includes the train door icon and Elevator Contact model, loaded
from the release JAR.

Stone slabs, stairs and walls move on contraptions and retain their stock-client models. Stair corners and wall arms update against their new neighbors on disassembly.

Regular, glass and encased fluid pipes can move together on a contraption. Bearings restore
their rotated openings and captured brackets after restart. Regular and glass pipes leave
source water behind and take on water at the destination. The restored line passed a
tank-to-tank transfer. Regular pipes use the released body for each connection mask, including
the casing around crowded junctions. Encased Fluid Pipes draw the released open and flat panels
on the matching faces and carry the drain and connector when mounted beside a tank. Mechanical
Pumps also draw drains at their fluid ports on stationary and mounted pumps. Regular pipes bake
plain and detailed connectors into their block models and draw rims and drains on the appropriate
faces. Mounted pipes choose the fittings against the captured neighbors. Stationary Glass and
Smart Fluid Pipes draw open rims and tank drains. Fluid Valves draw tank drains and a pointer that
turns as the valve opens and closes. Mounted Fluid Valves retain their pointer angle and carry their housing,
idle shaft and fittings through restart. Glass and Smart Fluid Pipe fittings follow mounted pipes
through restart. Smart Fluid Pipes also keep their filter and
preview on contraptions and rotate their mounting face on landing. Mechanical
Pumps carry the housing and idle cog on contraptions, rotate their facing on landing, and
reconnect to a matching cogwheel at the destination.

A seed `20261126` bot run on Pumpkin `d00c06a60` placed 32 lines of 128 regular pipes.
The resource pack baked all 4,032 interior pipes and used 64 rim displays at the open ends.
The preceding build used zero fittings. From the pre-fill byte counter to four seconds after
the last fill, the bot received 28,519 bytes before and 38,464 bytes with fittings. The following
15-second sample recorded 527.1 versus 529.4 MiB server RSS and 0.32% versus 0.30% server CPU.
These are single pack-profile samples with one bot. The Java client rendering check remains open.

Encased Chain Drives and Adjustable Chain Gearshifts also move on contraptions. A quarter
turn can reverse the end caps. A landed Gearshift reads power at its new position.

Contraptions can assemble beside unattached blocks outside the supported movement set.
Ordinary vanilla full cubes with normal piston behavior move from the world into the
contraption and return at the rotated positions. Vanilla slabs, stairs, walls and fences
can also move. Waterlogged shapes leave source water behind, and landed fences and stairs
recompute their neighbor connections. Vanilla torches and ladders move with their
supporting block, including waterlogged ladders. Other attached blocks and more block
entities still need movement rules.

The 56 walls add 18,144 complete block states. A fresh Create-only world reaches runtime state 60,805, leaving 4,730 IDs in the current 16-bit range. In two matched 4,096-wall placement runs, the wall overlays used 417–423 MiB server RSS and sent 1.124–1.126 MB of captured payload per bot. The stock walls used 387–395 MiB and sent 42–50 KB. The stock-client frame and seam checks are in [CLIENT-CHECKS.md](../CLIENT-CHECKS.md).

The 18 pane families add 576 states, bringing the Create-only runtime maximum to 61,381.
The three framed and tiled textures using spare waxed copper bar states spawn no placed entities.
In two 4,096-pane captures, those carriers sent 54–55 KB per bot at 369–395 MiB server RSS.
Vanilla panes sent 39–44 KB at 388–394 MiB RSS. The Oak Window display path sent
1.044–1.047 MB at 406–426 MiB RSS with 4,096 displays. These runs measured packets
and server memory. The frame timing and transparency checks need the official client.

The three metal bar families add 96 block states and use one display per placed block.

## Storage, redstone and display release inventory (issue #71)

Source: Create `mc1.21.1-6.0.10`, commit `ac0c444d9828da3453ae8cc65338e8de063286fb`,
`AllBlocks`, `AllItems` and `AllBlockEntityTypes`. IDs below are in the `create` namespace.

| Release blocks/items | Block entity | Remaining acceptance |
| --- | --- | --- |
| `item_vault` | `item_vault` | Stationary multiblock topology and shared member inventory scenario-verified across restart and split/rejoin. Vertical-face wrench use rotates only the clicked member and clears its old controller; side-face use preserves the group. Fresh/restart scenario verifies three-member split/rejoin with exact physical stacks and components. Mounted vaults capture every connected physical member, preserve distinct per-member stacks and components through restart while assembled, rotate controller/axis on yaw and reform as singleton inventories on sideways rotation. Moving harvesters insert into the member slots; fresh/restart scenarios verify no duplicate item drops. Train Observer cargo filter can read mounted vault slots (runtime train check pending). The Portable Storage Interface reads and writes captured vault slots through their item handlers. The host output cap of 256 slots, comparator and full-size assembly save limit remain. |
| `item_hatch`, `creative_crate` | `item_hatch`, `creative_crate` | Selected-stack filtered hatch insertion and Creative Crate ghost sample, exact-component bottomless chute and hopper supply, hopper voiding and empty-filter extraction rejection scenario-verified across restart. Empty-hand sneak bulk deposit from slots 9–35, partial capacity, filter rejection, exact components and hotbar preservation scenario-verified across restart using player slot CAS. Mounted Creative Crates retain the exact sample, void mounted harvester drops, and resume bottomless hopper supply after disassembly/restart; moving sample display is implemented. Mounted extraction via portable interfaces and real-client visuals remain. Occupied-hand sneak dispatch requires host #347; crash-atomic player-to-container transfers remain. |
| `white_toolbox`, `orange_toolbox`, `magenta_toolbox`, `light_blue_toolbox`, `yellow_toolbox`, `lime_toolbox`, `pink_toolbox`, `gray_toolbox`, `light_gray_toolbox`, `cyan_toolbox`, `purple_toolbox`, `blue_toolbox`, `brown_toolbox`, `green_toolbox`, `red_toolbox`, `black_toolbox` | `toolbox` | 128 states across 16 colors; compartment filters, managed menu insertion/withdrawal and hopper automation scenario-verified across restart. Survival dyeing preserves contents, filters and dye count across restart. Stock-client empty-hand sneak-use equip menu binds an exact-component compartment to any hotbar slot, replenishes/returns surplus to half stack within 10 blocks using atomic slot/entity CAS, disconnects on incompatible replacement and preserves binding across restart. Explicit unequip returns the bound stack; incompatible equip relocates into existing filtered toolbox slots, then slots 9–35, without creating new filters; verified across restart. Survival mining returns nearby bound stacks and preserves the toolbox contents, filters, UUID and custom name in a portable item, with no extra drop in the tested path; replacement after restart verified. Mounted toolboxes retain their exact filtered compartments, color, custom name and UUID, accept actor harvest drops and restore facing and waterlogging on disassembly; piston harvest and bearing fresh/restart scenarios pass. Mounted extraction interfaces, binding edge cases, immediate attack pickup (#332), non-player loot payloads, release radial GUI, open-menu behavior (host #362) and dynamic comparator output (#349) remain. Empty-compartment filter reset through the stock-client equip dialog removes old bindings and permits refiltering, verified across restart. Same-type damageable tools and belt connectors share compartments; distinct components are kept separate, and returning belts clears the pending shaft selection while retaining other data. Tool durability changes, restock/unequip, belt storage and rejection of nested toolboxes/shulker boxes verified across restart. Unlike the release, restocking does not combine differently tagged belt stacks. |
| `linked_controller` (standalone item), `lectern_controller` (block only) | `lectern_controller` | Handheld frequency binding and six input actions; lectern survival conversion, exact stack swap, mounted wireless input, release and range expiry scenario-verified across restart. Redstone Links now travel with their supporting blocks and their two exact frequency stacks, render the frequency icons while mounted, leave the world network while virtual, rotate facing on disassembly and resume using destination power; scenario-verified through restart while assembled and after disassembly. Ghost editor, movement suppression, released controller rendering and real-client moving-link visuals remain. |
| `analog_lever` | `analog_lever` | 12 states; click strength and delayed redstone output scenario-verified across restart. Client tint, particles and goggles text remain. |
| `pulse_repeater`, `pulse_extender`, `pulse_timer` | Matching IDs | Timed redstone, inversion, and server-authoritative interval editing (2-72000 ticks, tick/second/minute rows) scenario-verified across restart. Empty-hand sneak-use on top opens a two-step dialog; release long-press scroll board and client visuals remain. Clipboard captures the exact release Timings Row/Value alongside inversion; attack-to-paste depends on #332. |
| `display_link`, `display_board` | `display_link`, `flap_display` | Display Link (12 states): two-click target selection, stored offset, Redstone Power and Nixie sources, Nixie row updates, destination-line selection, powered inhibition and restart scenario-verified. Combine Item Names reads centered stacks from up to 32 consecutive Depots and mechanical belt segments, preserves custom components and ordinary item/block translation keys, and updates Nixie row text across restart. Threshold Switch Fill Level supports measured-capacity percentage and destination-width progress bars; placement on the switch, both Nixie row members, 0/50/100% capacity and restart are scenario-verified. Smart Observer Count Items and Fluid Amount sources read the observed vanilla inventory (simulated slot extraction) or supported Create tank, respect its filter, leave inventory unchanged and update after restart. Smart Observer List Items groups exact-component visible stacks by descending count, and List Fluids reads the filtered supported tank. Both number formats, board row bounds, shrinking lists, manual row preservation and independent link rows across restart are scenario-verified. Mod-owned item-handler enumeration, multi-tank handlers, release split-flap numeric layouts, unloaded-link reservations and sign/Nixie list rendering remain. Redstone Power supports numeric and target-width progress-bar modes, and the companion label editor supports the current single-line sources (except Nixie-to-Nixie). One-use label sessions revalidate the player, link incarnation and configuration. Fresh/restart Nixie scenario verifies editing, clearing, switching modes and both row members. Board/sign bar rendering, full Unicode/punctuation input, weighted ejectors, special item translation keys and server-side localization for sign output remain. Vanilla sign target writes a selected literal line on both sides, including fresh signs and restart. Hanging signs are also supported; ordinary and hanging signs flatten literal components to the release 90/60 UTF-16 length limits, retaining complete Unicode characters. Fresh/restart scenario verifies the 60-character limit, both sides and live updates. Remaining sign gaps: server localization, persistent multiline reservations and concurrent native sign editing. Display Board (32 states): rectangular 2×2 controller, small-cog drive, minimum speed, line text/color/glow, independent link updates, stopped drive and row separation scenario-verified across restart. Selected clipboard page import splits entries into literal lines starting at the clicked line, clips overflow, and persists across restart. Either hand can apply dye and glow ink with drive stopped, or a named tag and clipboard with drive running, without consuming the item. Remaining: complete source/target catalog, labels and formatting, selection clearing on successful stacked placement (#425), translated/dynamic clipboard text and board glyph animation. |
| `nixie_tube` (orange), `white_nixie_tube`, `magenta_nixie_tube`, `light_blue_nixie_tube`, `yellow_nixie_tube`, `lime_nixie_tube`, `pink_nixie_tube`, `gray_nixie_tube`, `light_gray_nixie_tube`, `cyan_nixie_tube`, `purple_nixie_tube`, `blue_nixie_tube`, `brown_nixie_tube`, `green_nixie_tube`, `red_nixie_tube`, `black_nixie_tube` | `nixie_tube` | 512 states; dyeing without loss of text, analogue input, name-tag rows and individual clearing scenario-verified across restart. Offhand name tags, dye and selected-page clipboard text update mixed-color rows without consuming the held item; fresh/restart scenario passes. Colored variants have release loot; glyph rendering, dynamic text and display-link sources remain. |
| `clipboard`, `placard` | Matching IDs | Placard item ownership, exact-component probe and redstone pulse scenario-verified across restart. Clipboard registers 48 states; diode inversion capture, exact payload placement, restart, sneak pickup and support-removal drop verified. Page merging (including release duplicate semantics, checkmarks and omission of copied icons/amounts) and exact-component link-frequency capture scenario-verified across restart. Diode timing Row/Value capture verified across restart. Held and placed page editing through companion screen: text addition/editing, checkbox toggles, page selection, removal of checked entries and restart persistence scenario-verified. Exact slot/entity preimages guard edits; read-only rejects text mutations. Attack retrieval/paste (#332), release multiline/Unicode text input, complete editor visuals and item model overrides remain. |
| `haunted_bell`, `peculiar_bell`, `desk_bell` | Matching IDs | Stationary ringing, redstone, directional strikes, cooldown and soul-fire conversion scenario-verified across restart. Direct Haunted Bell placement starts the released 20-tick soul effect without ringing; Peculiar Bell placement above soul fire keeps the selected attachment before conversion. Conversion starts a new bell rather than inheriting the Peculiar Bell's ringing direction and cooldown. Mounted bearing start/reversal/stop sounds and persisted 65-tick haunted recharge; elevator arrival sounds (not departure) and saved pending arrival are scenario-verified. Bell actors remain inactive on train carriages. Held haunted bells in either hand warm up for ten ticks and emit radius-three pulses with the released repeat gate; pulses from held, mounted and stationary bells share non-overlap reservations and a 100-tick post-expansion wait. Timing and overlap unit-tested; held-item survival/spectator/restart exercised by headless scenario. Real-client animation and soul effects, exact vanilla spawn-position predicate and other actuator cases remain to verify. |

Item Hatch accepts offhand filter configuration and deposits the selected hotbar stack when its opening is clicked with the offhand, retaining the offhand item. Sneak-use over the filter hitbox deposits non-hotbar inventory instead of editing the filter. The fresh/restart scenario verifies partial capacity, exact component-bearing stacks, offhand conservation and filter persistence. Occupied-hand sneak dispatch still depends on #347.

Creative Crate sample editing accepts either hand and leaves the installed sample intact when the player sneaks. Fresh/restart assertions verify exact damaged samples, offhand and main-hand conservation, hopper supply, replacement and ordinary empty-hand clearing.

Smart Observer's Read Package Address Display Link source is scenario-verified with the first matching visible container slot, wildcard address filtering, empty output when no package matches, unchanged package contents, and looping Chain Conveyor packages across restart. Travelling packages are excluded as in the release. Mod-owned container enumeration and actual client glyphs remain pending.

Peculiar and Haunted Bell successful player strikes award the vanilla `minecraft:bell_ring` statistic. The large-bell fresh/restart scenario verifies three accepted strikes persist and that vertical strikes, Haunted Bell cooldown rejection and redstone activation do not increment the statistic. Exact soul spawn-placement eligibility is tracked in #616.

Linked Controller sessions accept the selected main-hand controller or the offhand controller, reject spectator input and expire when neither hand holds a controller, the player disconnects/dies, or the lectern is no longer accessible. Mounted input uses the player position as in the release. Fresh/restart handheld and mounted scenarios verify offhand input, independent frequencies, hotbar invalidation, spectator release, retained exact controller stacks and lectern range expiry. Sneak-use the selected controller to edit its twelve frequency samples in a stock two-row inventory, copying one item from the cursor or clearing with an empty cursor. Duplicate samples are allowed; exact held-stack preimages prevent stale edits. Fresh/restart scenario verifies ghost copy/clear, seven real diamonds retained, unrelated custom data preserved, wireless output from the edited sample and stale replacement rejection. Accepted presses/releases use the released private item-frame sound at pitch 0.75/0.5; lectern mounting/swapping and removal use the released book and item-frame sounds. Removal offsets the dropped stack toward the lectern facing. The expanded fresh/restart scenario verifies sound delivery, wireless release and exactly one removed controller retaining its marker. Owner-slot locking, immediate screen invalidation, shift/drag/creative-clone ghost policies (#632), released GUI, audible presentation and client movement suppression remain pending.

Andesite and Brass Tunnel Accumulate Items sources count successful belt entries before lateral splitting, ignore blocked retries and powered links, persist counts and reset on falling redstone signals. Fresh/restart scenario verifies both materials, count 5, subsequent unpowered count 8, powered count held at 5 and reset to 0 on release. Item Throughput uses ten rolling samples, second/minute/hour scaling, persisted timestamps and inactivity state, and ignores arrivals while powered. Fresh/restart scenario verifies both tunnel materials, a nonzero sign rate, interval changes without losing samples, inactivity and zero output, and powered suppression. Exact passive refresh timing and visible glyphs remain pending.

Factory Gauge Status reads the ordered linked panels, includes item names and released status colors, and offers shortened and full-number formats. A powered 2×2 board scenario verifies the rows and saved format across restart. The versioned `create:display_sources` service lets add-ons register source modes and callbacks; provider registration, output handling and ABI layout are unit-tested, with actual add-on integration and client rendering pending.

Item, fluid and Factory Gauge list sources now save the released split-flap section layouts: right-aligned number, optional shortened suffix or single-flap fluid unit, and remaining-width alphabet section. Fresh/restart list and gauge scenarios verify the separate text sections, format changes, shrinking lists and independent/manual rows. Real-client flap animation and sign localization remain pending.

Display Boards persist nonzero first-line reservations in the controller's `DisplayLink.LineN` compound, using released packed block positions. Multiline sources stop at another live or unloaded link's reservation and remove it when its owner is known to be absent. The fresh/restart list scenario confirms saved ownership, inhibition while the owner is powered, and cleanup when removed. Unloaded-owner retention is unit-tested at the reservation boundary; a live chunk-unload check remains. Native sign persistence and guarded text editing depend on #593.

Single-line board sources use released alphabet, numeric, and wide-pixel flap layouts, with separate label and value sections. Numeric Nixie text uses the numeric cycle. Fresh/restart board and Nixie-label scenarios verify mode changes, saved labels and section widths, full-signal bars, and stopped-board gating. Actual animated glyphs and sign localization remain client/host gaps.

External single-line Display Link providers can now declare numeric or wide-pixel progress layouts per mode through the existing `create:display_sources` registration flags. Unflagged modes retain the alphabet layout; conflicting flags and multiline layout overrides are rejected. Registration and layout selection are unit-covered. Additions accumulator provider adoption and its live board/restart scenario are tracked with #67.

The mechanical Cuckoo Clock crafts from a plank, Andesite Casing and a clock. A shaft
at the rear drives the hands and the two figures. Display Links read twelve- and
twenty-four-hour time or a stopwatch reset by redstone. The restart scenario keeps
the running stopwatch's start tick, shows the elapsed time, and shows dashes at zero
speed. The 26.3 client crafted and placed the clock, saw both figures, heard their
sounds and read the frozen clock time after restart. The stopwatch uses the server's
saved game time ([#2108](https://github.com/devmogged/moddedMC-rust/issues/2108)).
The Mysterious Cuckoo Clock and Weighted Ejector remain tracked in
[#898](https://github.com/devmogged/moddedMC-rust/issues/898).

Toolbox Deposit all matching items implements the selected-box release disposal action in the stock-client equip dialog. It scans all 36 main inventory/hotbar slots, fills only previously filtered compatible compartments, preserves exact component-bearing overflow and removes the player's bindings to that toolbox. The fresh/restart scenario verifies a full 256-item compartment, overflow, untouched mismatched/unfiltered items and disconnection even when the bound compartment and hotbar slot are empty. The release radial-menu multi-box shortcut remains a client gap.

Smart Observer reads owned vault groups, Toolbox physical slots (not compartment ghost filters), and the Creative Crate's maximum-sized sample. The same read-only inventory path supports presence, count, list and package-address sources. Fresh/restart owned-storage scenario verifies combined vault counts, split membership, Toolbox filtering, unchanged inventories and bottomless sample clearing. Other mods' arbitrary item handlers and multi-tank handlers remain unexposed.

Toolbox managed inventory writes validate all physical and padding slots against the host-provided preimage before applying the proposed mutation. The fresh/restart stale-menu scenario changes the backing stack from five marked ingots to nine differently marked ingots while the screen is open, verifies the stale shift-click transfers nothing, then withdraws the exact nine replacement ingots after restart. This prevents stale slot overwrites; crash-atomic block-entity/player persistence and open-view synchronization remain separate gaps.

Threshold Switch and Fill Level now measure native vault groups, Toolbox physical slots and both Creative Crate slots independently of the host automation slot limit. Fresh/restart scenario verifies filtered count 12/3840 in a three-member vault, split capacity 5/1280, Toolbox 9/2048, crate 64/128 (50% on both Nixie Tubes), clearing, a nonstackable sample's 65-slot-item capacity and a 480-slot vault's 30720-item capacity. Host comparator and arbitrary mod inventory support remain pending.

The versioned `create:threshold_observables` service accepts a block owner's scalar range and formatted readout, samples independently of item filters, and persists the signed minimum for normalized Fill Level. ABI layout, registration, formatting sink and signed range unit tests pass; ordinary inventory, fluid and Fill Level fresh/restart regression scenarios pass. Native rope and elevator pulleys expose absolute Y using world height bounds. Rope pulleys retain stopped offsets; elevators reset their observable to the upper limit on disassembly. The rope pulley fresh/restart scenario verifies -64..65, 65y/64y thresholds, 59y when lowered, 95%/100% display updates and lamp hysteresis. The elevator fresh/restart scenario verifies the primary readings 101y and 105y, the unpowered passive mirror's own 108y reading, mirror-click disassembly, and both readings reset to 108y across another restart. Changed switch readings immediately notify attached links rather than waiting for passive refresh. Accumulator cross-DLL provider and client readout remain pending.

The `create:value_settings` v1 service dispatches scroll-setting reads and guarded writes to owning mods. Creative Motor signed RPM selection, stale-menu rejection, release `Speed` clipboard capture and restart persistence pass the server scenario. Add-on providers, clipboard attack-paste (#332) and the exact graphical scroll board remain pending.

Max Enchanting Cost reads the enchanting table's two bookshelf rings, requires a transmitting block between each provider and the table, caps power at 15, and uses the release's random third-slot cost calculation. The fresh/restart scenario verifies no shelves, level 30, blocked shelves, restored shelves and removal. Direct placement against interactive source blocks requires #480; custom enchantment-power bonuses beyond the vanilla block tags and actual client glyphs remain pending.

Boiler Status reads live tank-controller size, water supply and heat levels from any member of the tank. The fresh/restart board scenario verifies the four-line idle status, separate label and wide pixel sections, heat changes and insufficient-space fallback. Sign bar components and active/passive level formatting are unit-covered; actual client glyphs, localized text and lectern book targets remain pending.

Current Floor reads the last visited elevator contact's short name. The elevator initializes default floor numbers using the release naming rules and broadcasts intermediate and destination floors to all contacts, immediately refreshing attached display links. Fresh/restart scenario verifies a three-floor column, up/down travel and sign output.

Entity Name reads the actual stationary seat passenger, not nearby mobs, and uses the host's plain display-name lookup. The fresh/restart Nixie-row scenario verifies a player's name, an empty seat, a named pig, the saved label, a live rename and clearing when the rider is removed. Placing a Display Link against the seat no longer mounts the player. Visible glyphs and localized default mob names remain to verify in a real client.

Only the base orange Nixie Tube is registered as `nixie_tube` in the release; the generated
`orange_nixie_tube` resource does not represent a separate registered block. All colored toolboxes
have their own block item. The release's data and original asset JAR remain the authority.

## Recipe gaps by serializer

### Logistics inventory (issue #70, Create 6.0.10)

Release scope, from `AllBlocks`, `AllItems`, `AllBlockEntityTypes`, `AllEntityTypes` and
`content/logistics`:

- Blocks and block entities: Packager, Re-Packager, Frogport, Chain Conveyor, Stock Link
  (`packager_link` block entity), Stock Ticker, Factory Gauge (`factory_panel` block
  entity), Redstone Requester; 16 dyed Postboxes (shared `package_postbox` entity);
  16 dyed and Andesite, Brass and Copper Table Cloths (shared `table_cloth` entity).
- Standalone items: four standard cardboard package styles (12x12, 10x12, 10x8, 12x10),
  ten rare styles (Creeper, Darcy, Evan, Jinx, Kryppers, Simi, Starlotte, Thunder, Up,
  Vector), Package Filter and Shopping List. Each block also has its corresponding item.
- Entity: `create:package` (physical package).
  Stationary physical package placement and empty selected-hand pickup now
  use a persistent native interaction carrier with a transient item display.
  The release style dimensions and face offsets are used. The fresh-world
  and two-restart `create-logistics-package-entity.txt` scenario passed with
  artifact SHA-256 `468DA37F6E7F4D9C29A61D00AFCF205D28B9BE90ED3917BFE437CF233DAFA660`:
  placement debits the hand, an occupied selected slot prevents pickup,
  the loaded actor/display reappear after restart, and exact package contents
  return once to the selected slot. The actor is not yet a full living package:
  dropped item conversion, damage, stacking collision,
  transport centering and full visual parity remain.
  Clicked-hand pickup uses the host's exact hand/entity transaction and
  opt-in empty-hand client prediction. On `dea649b50d`, 438 Create tests,
  strict Clippy, fresh/restart package-entity and package-throw scenarios,
  and the real-client physical-package fixture (107/107) passed. Both
  occupied hands preserve the actor and inventory; an empty main or offhand
  receives the exact addressed box once, with pickup sound. Vanilla
  Interaction behavior is unchanged. Three inspected captures show the
  placed box, the recovered offhand box and retained main-hand sticks after
  reconnect. Archive `E468D86340AB138378B9DC342AF1A47D3C568AABAD85737DF1BE1C667BB02F29`,
  server `EF8DD68198371DA7BF3FCBB03146CB0141B8E62A9C41861C8F6D85CB1FDF3560`;
  the staged archive hash matched in all three runs. Report:
  `cache/p70r/afdc06d5c70356166068214a13df3f1d/run-000001a252fcc248-bb839d5926e0424d867e079c771fba65/report.json`.
  Headless logs: `run/p70-current-create-logistics-package-{entity,throw}/scenario.log`.
  Forced-crash acceptance for the Create consumer remains untested.
  Charged throwing uses the release's charge curve, 0.1 cutoff and initial
  position/motion; survival consumes one package only after successful spawn.
  `create-logistics-package-throw.txt` passed with SHA-256
  `0199E4B1C882B0737BBFD8FEC3CCA711DBA80A1834993403114794AF60B52E91`:
  a fully charged package reached a solid wall and its exact addressed stack
  was retrieved after restart. The host uses the generic eating animation
  and a 65,535-tick timer, not the released bow animation and 72,000 ticks.
  Host hand, damage, dropped-item and animation parity is tracked in #418.
  Water contact transitions a physical package to a persistent pending spill
  and emits each complete stack once, compensating on rejected spawns.
  `create-logistics-package-water.txt` passed on SHA-256
  `DF6387C81D326F060D6328B5C58A5B7164EEFAF413677C8D9C998C58F611E385`:
  the carrier/display vanished, two item entities survived restart, and the
  player collected exactly 17 diamonds and 11 emeralds. The same exact
  recovery passed for a waterlogged open trapdoor in
  `create-logistics-package-waterlogged.txt` on artifact
  `225A9587F68066941094B3ED9BDE58AE79D195FC9D554EAD39308EF42CC1E82A`.
  Water destruction now emits the released pop sound and one full-stack item
  particle. It attempts one creature spawn per original egg slot, retaining
  the remainder or the full rejected stack in the persistent spill queue.
  Candidate `18ae139738` passed the fresh/restart destruction-with-eggs
  scenario (one pig, no zombie, three persisted drops, exactly one pig egg,
  two zombie eggs and 17 diamonds recovered). Actual 26.3 client water
  destruction passed 59/59 and egg destruction passed 72/72 on archive
  `FFE60F72B2682D6EBF7DF665D154D1289C2A2D6E6C5B2D347F6E31B6F54991F5`,
  server `1B140467A09DFFDF768731423EC4A4481CC257FC8F396E231A118199E0078829`.
  Five screenshots inspected across both tests. Reports:
  `cache/70-current-package-water-client-v1/5afa9074be175fa68ce7074b1481a6d9/run-000001a25096a9e0-42bcb1d235084c39874f40caf1152614/report.json`
  and `cache/70-current-package-destroy-eggs-client-v1/d9bb5672e9387922948cc3d6a454e705/run-000001a2509789bf-4e3584008bf74fab88ab46a9e4f71f34/report.json`.
  Isolated landing candidate `0a07b730b3` also passed 438 unit tests, strict
  Clippy, all three fresh/restart destruction scenarios (egg, water and
  waterlogged), and real-client water 59/59 and egg destruction 72/72.
  The exact archive `8F4F6A8F9592206A33CDAE5259E94839A1FF03EB9CC1A5DABC8009B9CEB276BB`
  was verified in each headless run, against compatible server
  `EF8DD68198371DA7BF3FCBB03146CB0141B8E62A9C41861C8F6D85CB1FDF3560`.
  Five inspected captures show the original box, water spill, pig and drops,
  and exact recovered stacks. Reports under `cache/d70r`; spill is not crash-atomic.
  Sneak-opening a package attempts one spawn per contained spawn-egg stack
  at the release horizontal-look position, returns one fewer egg on success,
  and preserves the full rejected stack. The corrected fresh/restart
  `create-logistics-package-eggs.txt` scenario passes with one surviving pig,
  one pig egg, 17 diamonds and one rejected zombie egg. The actual 26.3
  client passes 70/70, with two pop sounds and ten exact-model particles
  of each package style; three captures inspected. Candidate `18ae139738`,
  archive `FFE60F72B2682D6EBF7DF665D154D1289C2A2D6E6C5B2D347F6E31B6F54991F5`,
  server `1B140467A09DFFDF768731423EC4A4481CC257FC8F396E231A118199E0078829`.
  Report: `cache/70-current-eggs-client-v2/d59d1838b6822a9bef1d9ce0a7720bc9/run-000001a2509549c1-678c4c40aaf040ce8faf61b7920729f9/report.json`.
  Isolated opening slice `e18c694b76`: 437/437 unit tests, strict Clippy,
  package and real-client 70/70 passed on archive
  `B7EAEAE406BAE10CF0E9504EC4CC6308E5F8D92C536AC88B8FF26A9F5B065143`,
  compatible server `8A78B9206E2F6E12AA081E97EEC75B39EB8576A3F4952C96CF3B94E1CC7A76D8`.
  Three inspected captures show the pig, the returned eggs and 17 diamonds
  after opening/restart. Report:
  `cache/70-package-opening-current-client-v1/d59d1838b6822a9bef1d9ce0a7720bc9/run-000001a2521bbf78-5427f384bae042588d3646479031dcba/report.json`.
  The first headless run used a stale archive due to #2533. The exact-archive
  fresh/restart rerun passed (`run/70-exact-package-eggs/scenario.log`),
  with the staged archive hash explicitly checked against the frozen artifact.
- First implementation slice: 36 Packager/Re-Packager block states, package payloads,
  address matching, redstone packaging, manual intake and pickup, fragmented order
  reassembly and persisted output queue. Unit-verified; fresh server and restart
  scenario evidence pending. Separate container and custom-entity writes are not
  crash-atomic (see issue #50). Package throwing, entity physics, managed address
  screens, automation extraction, port/chain transport, stock requests, gauges,
  table cloths and shopping workflows still need implementation and validation.
  Packager and Re-Packager now expose their finished output to hoppers, funnels
  and chutes through exact stack extraction; insertion rejects queued outputs.
  `create-logistics-packager-output.txt` passed on SHA-256
  `A2551063C30FF165574514A3FD73AD41AE129CC913AA376D834A2923ACBBDDF0`:
  redstone packaging into a hopper, animation-gated Re-Packager extraction
  through a chute and exact destination contents after restart. Direct funnel
  extraction shares the chute implementation; real-client animation is pending.
  Released hatch, sliding tray (distinct regular/defrag models), half-cycle
  package projection and two timed sounds are implemented, without adding
  registered block states or persistent display entities. Three new unit
  tests cover curve symmetry, package visibility and all six translation
  directions; strict Create Clippy and 413 tests passed. New headless
  `create-logistics-packager-visuals.txt` passed fresh/restart, checking one
  hatch/tray/held package per machine, preserved payloads and display removal
  on extraction/break, on archive SHA-256
  `050477DFCAAC0642101B8D2F53998B619EC03C60A0608F73326016101B65FBD6`,
  cached server `357c113fa37b`. Current-base archive
  `33FC3BA43FDECCBDD046AEC9EFADBF2B5899B059A9A54F1C90BC18E00F2C5875`
  and server `991939AF4E0727446D65581B5B51B46ABBB4AC5FCF26B9DB3A8536BAEE2D7ADA`
  (engine `a7689bc090d8`) passed 93/93 outward and 68/68 inward actual-client
  steps. Both sounds, exact inventory conservation, restart and display
  cleanup passed. Reports are under `cache/70-packager-animation-a768-client-v6`
  and `cache/70-packager-inward-a768-client-v3`. Inspected moving, active and
  restart captures show near-black machine bodies over a lit floor;
  #1978 and candidate #2014 remain relevant. Candidate server
  `4E583B371CC407793F04931958FAB54E386BB37476D9E3B36240BE1034BC0CF0`
  inward run was blocked before execution by the occupied graphical slot.
  The strict three-model light fixture exposes a distinct transient part issue:
  with that candidate and the old archive, the body passes but the hatch samples
  zero skylight. The mod now tags exterior hatch, tray and package geometry for
  actual neighboring world light. Scoped fmt, strict Clippy and 418 tests passed
  at `fb5a10440` (archive SHA-256
  `9807B8EEF3143E64BD2635C3E9D5D15A7C67BB0EAFADD6540A25B44E2E1F84E4`).
  The old candidate refuses the new archive because it lacks recipe discovery.
  Newer server snapshot `4FBA2053C7D7B48E41E124110F4ECC912F4A4EA54609C68750EE5E67381E1945`
  loads it but lacks the exterior marker on the host Packager body. Both
  mod-part markers and extracted skylight 15 pass. The isolated part diagnostic
  passes 48/48 with 15 daylight, 0 enclosed, 15 reopened/restarted; inspected
  captures show normally lit hatch/tray but black body. Reports are under
  `cache/70-packager-strict-light-fixed-v3` and `cache/70-packager-part-lighting-v1`.
  Full `tests/client/create-logistics-packager-lighting.txt` now passes 55/55
  twice on the integrated server (SHA-256
  `D4F8CC0D5588B3630295DFABFFB4745D36017151F8CEB6546C1CAA3C490601AE`,
  documented build 70ffa9b5b on 086bab977), including the rebuilt archive
  `91EA7CF37E8C87B04957C05DF98925C8A0A1187BC7ABA10912F60BB792850233`.
  Current-base fmt, strict Clippy, 419/419 tests and fresh/restart headless
  lifecycle all pass. The extracted body, hatch and tray skylight is 15
  in daylight, zero enclosed and 15 reopened/restarted. Both frames show
  textured geometry. Report: `cache/70-packager-rebased-light-v1/01a5aef708d35546f4c271629db5ecf5/run-000001a244cd026c-ef30ff6d51a44adc9ce5da22d7457c2c/report.json`.
  Headless log: `run/70-packager-rebased-headless-v1.log`. The same rebuilt
  archive and integrated server pass outward 93/93 and inward 68/68.
  Outward report: `cache/70-packager-rebased-outward-v3/ba0f84f2c344c4f46a0c6ee08e7fb2d0/run-000001a244d1dbcf-f9114a53739f43f99fc3a698a947cafc/report.json`.
  Inward report: `cache/70-packager-rebased-inward-v2/cfab3480aca78b0aa0e90f6161286dca/run-000001a244d780e4-ccb81fc27be0469994ce24800a87e08e/report.json`.
  Ten animation screenshots inspected: the bodies are textured, the inward
  box and open hatch are visible, and cleanup is verified; the outward
  camera is partially occluded by the chests. Exact audiovisual comparison
  against the release remains separate. No Create, API, companion or host
  production paths changed between 629708595 and rebase a3562851b.
- Port inventory slice: 257 additional states (one Frogport and 16 states
  per dyed Postbox), 18 package slots, full-stack NBT with sparse slot indices,
  address-aware automation insertion and Frogport extraction, managed inventory
  and separate guarded address editor. Frogports export matching packages to the
  inventory below, retaining the exact payload when blocked and retrying on the
  lazy tick. Fresh/restart scenarios cover packaging, manual pickup/unpacking,
  port insertion, payload persistence and blocked export recovery. A shared SDK
  extraction callback now registers all package ports alongside the Item Vault
  without changing the ABI. Using a clipboard on either port appends its address
  to the first available page, suppresses both hash-prefix spellings of existing
  addresses and ignores blank addresses. The fresh/restart scenario
  `create-logistics-port-clipboard.txt` passed on SHA-256
  `EC73C3F9B5FB9EF89FF27960856B236AEA564ECCDA855006B93EA000D5498113`.
  The guarded standalone address editor now accepts wildcard punctuation and
  slash, with a 25-UTF-16-unit limit. The real-client Package Filter fixture
  entered `Depot/[1-4]*`, verified exact saved bytes before and after restart,
  and reopened the editor with the restored address (37/37 steps).
  The managed inventory protocol still lacks integrated text fields. Target
  connections, adjacent outbound pulling and animations were initially pending.
  Loaded train mail now supports a stock-client two-click station selection,
  five-block range, persisted relative station target and addressed exchange
  with mounted chest and vault storage. `create-logistics-train-mail.txt` passed
  on SHA-256 `5F8D6CA886ADAEF21456B635388DDC080E1C5A5BFD7AC2497A1D2B5026B2418A`:
  two selected stations, seventeen diamonds shipped to the destination,
  eleven emeralds retained at the origin, restart and disassembly preserving
  the original double-chest contents. The dedicated
  `create-logistics-train-vault-mail.txt` scenario passed on the same package:
  mail delivery, restart, two-member vault reconstruction and exact remaining
  inventory lists (no duplicated package in either member). Offline mail
  now mirrors bound Postbox inventories into the station save, exchanges mail
  with unloaded stations, and restores the pending inventory only against its
  exact preimage and persistent mailbox identity. The fresh/restart scenario
  `create-logistics-train-offline-mail.txt` passed on SHA-256
  `1758D72A6D494AC6A8801927B59A5C47EC58DEE7720FCACB9FF05AED7AC2452B`:
  an unattended train collected nine lapis and delivered seventeen diamonds
  while the station was unloaded, the pending buffer survived a restart,
  and subsequent loading, disassembly and restart preserved exact contents.
  Dynamic mail schedules select a reachable station from the actual outbound
  Postbox inventory or matching mounted train cargo, including unloaded
  stations. The interim schedule editor supports retrieval, delivery and
  retrieval followed by delivery with an optional address filter; instruction
  and selected destination survive restart. Both dedicated train schedule
  scenarios and the legacy one-way and cyclic train schedule regressions passed
  on the tightened routing package (`34A8D49A896021EDF475BB2046BE98640F9880F75C76DF2F2ADCF85E3020384E`).
  The general released timetable editor, arbitrary instruction sequences and
  conditions, other mounted inventory types and crash-atomic exchange remain
  pending. Postbox flags now follow inventory occupancy using the release hinge,
  raise/lower chase and sound events; loaded train exchanges emit particles.
  `create-logistics-postbox-flag.txt` passed on SHA-256
  `EE6470E31E36A6EFF1B35040F53E46DD548F952FF3CD88BB4F2D95FBF5CCCF76`:
  one lowered display, raised display after insertion, reconstruction after
  restart, lowering on removal and cleanup on break. Actual client rendering,
  sounds and particles still need visual verification. The Postbox now changes
  its released `open` property on the first/last live menu viewer using a
  guarded same-block state transition. The fresh/restart
  `create-logistics-postbox-manual.txt` scenario passed on SHA-256
  `72B78116433262612BA49E5A4B3BA6B6C8EAB183E9BBBE65819FF77DF5E9B17C`:
  two viewers, exact 17-diamond package retention, closing after restart and
  replacement isolation. Both barrel sound packets were observed; the
  single-viewer real-client fixture `tests/client/create-logistics-postbox-manual.txt`
  passes 96/96 on candidate `18ae139738`, archive SHA-256
  `FFE60F72B2682D6EBF7DF665D154D1289C2A2D6E6C5B2D347F6E31B6F54991F5`,
  server SHA-256 `1B140467A09DFFDF768731423EC4A4481CC257FC8F396E231A118199E0078829`.
  Ordinary shift-click rejects stone, recovers the exact 17-diamond Depot
  package after restart, and observes the open/close and flag sounds.
  The exterior-lighting regression passes 111/111 on `993b4f8692`, archive
  SHA-256 `2784CF964BB332C803E9F3B8D26E786E46629E35EFC09C6B2AB92A416AA02C97`,
  server SHA-256 `AF5F6B6468D1A336AC8D1EFEFCB7A83BEAD5AED7A627A6C33B0A63DAB66E7D15`.
  Extracted flag skylight is 15 outdoors, zero enclosed, and 15 with the roof
  removed; all six captures inspected. Report:
  `cache/70-postbox-light-client-v1/40542b552214c0c81bd75113fa55c5c4/run-000001a25119f93d-73e9f53aaba34f12af87ff5c287a99b6/report.json`.
  Exact animation, train particles and multi-viewer client acceptance remain
  open. Managed package-port clicks
  now explicitly compare all 18 slot preimages (including complete package
  components) before committing. The fresh/restart
  `create-logistics-port-menu-preimage.txt` scenario passed on SHA-256
  `6CDB99A676B9A596B2D1C52E13D6C0F6F918D30ACFB25F7678483BF0ED518E3F`:
  a stale click transfers nothing and the replacement 17-emerald package
  can be withdrawn exactly once after restart. The baseline also rejected
  the stale transfer; this adds explicit port-side validation rather than
  claiming a demonstrated duplication exploit. The populated-inventory
  real-client regression for #1455 passed 90/90 on Create candidate
  `bffbc0f754`, archive SHA-256
  `2B5F21AF3EDDFF82A04AC9DF8CF5E4F454B2A9ED5E70D9B1D38CEFF1AA467EFC`,
  server from the chain-rider candidate `45b58cd70e`, SHA-256
  `D3D172F07430FB1FE6808051390D6EABCD240F173B1EDD4C3735A97906440C0D`.
  With player persistence enabled, ordinary cursor pickup and return preserve
  the exact Depot address and 17 diamonds; stone remains in the player inventory
  and cannot be deposited. After restart exactly one package and three stone
  are recovered. Both captures inspected: the returned package and stone in
  the generic Postbox screen, then both items in the hotbar. Report:
  `cache/pb70/f6ea883618c02498e818f418c07492ff/run-000001a253e91f35-84eaab7daf474362981959aeab6e5fd1/report.json`.
  The staged archive hash matched; the fallback GUI and multiple-viewer
  graphical checks remain open. Total
  logistics state allocation in the initial port slice: 293 of 1,200.
- Chain Conveyor gameplay slice: one additional state (294/1,200 total).
  Reciprocal links consume chains according to distance and propagate real signed
  RPM and stress through Create's existing kinetic graph. Persisted looping and
  travelling packages retain their complete stack components; route advertisements
  use release priority and expiry. The fresh/restart chain scenario verifies
  two conveyors at 64 RPM, a two-chain debit, a selected Frogport target,
  delivery of 17 diamonds in an addressed package, and link cleanup on break.
  Chain costs are paid atomically across other main inventory slots, the selected
  slot, then offhand, in release order. Duplicate and unaffordable connections
  consume neither items nor a vanilla chain placement. The split-payment and
  original chain scenarios pass fresh/restart on SHA-256
  `45C267EB72B212217185025D5E0184C358EFC36D4DD399A26A7CFD09344241E7`.
  The transaction is not crash-atomic across player and chunk files.
  Sneak-wrench selection of the exposed strand disconnects the link, splits
  the kinetic network, refunds the chain cost in survival, and drops travelling
  packages with their original components. Normal endpoint wrench clicks mount
  the loop; the interim two-endpoint wrench disconnection was removed.
  Sneak-wrench pickup of a conveyor itself returns its chain costs and one
  conveyor directly to survival inventory, disconnects both peers and emits no
  loose chains. Creative pickup adds no items. The fresh/restart chain-wrench
  scenario passed on SHA-256 `5616E4C013F8B1F100D91BF01EBD048641EED6EE3CBF6D463F59997DDBCE0BAC`.
  Straight-chain Frogport targets can be selected via both connected endpoints.
  Packages addressed to the port transfer mid-span; reversing rotation moves the
  target to the opposite endpoint and preserves the target and delivered contents
  across restart. `create-logistics-chain-straight.txt` and the original chain
  regression passed with package SHA-256
  `918C8C8800BA0F2352480FA7A74747518679E5127AFC29424626067A33E5917B`.
  Direct mid-span selection now uses the server's clipped interaction ray and
  released strand OBB/selection dots. `create-logistics-chain-target.txt`
  passed fresh/restart on SHA-256
  `8493F04B54B50B332864A320C1CCCD8ABE33BD8669D6303D79EA8A038BEAF6ED`:
  Frogport selection at 1.9771198, exact 17-diamond package insertion at
  0.9771198, restart and delivery, sneak-wrench removal of both connections
  and exactly two chains refunded. Client selection outlines remain pending.
  Frogports pull outbound packages from the inventory below after their own
  inventory, only when the connected chain can accept them. Adjacent Packager
  outputs bypass the receiving-address filter once their animation finishes.
  `create-logistics-frogport-pull.txt` passed fresh-world and restart checks
  on SHA-256 `22A21225B7A8538BE2B86C401A7F1A508E954924C5FD7BDFA32131F3EFADE668`;
  a stopped chain retained all items, ordinary items and locally addressed
  packages stayed in the source chest, and both chest and Packager shipments
  reached the destination. Frogport catches now retain the exact stack in
  `AnimatedPackage` for ten ticks, prevent concurrent catches/pulls/exports,
  and resume the saved catch after reload. The `create-logistics-frogport-catch.txt`
  scenario freezes at nine ticks remaining with an empty inventory, saves,
  restarts, and delivers exactly one package containing 17 diamonds (SHA-256
  `F5DD3210497526FD664A46BF4A4A3FC0CE5CE0EF06A720F21B232C8E0D8E3807`).
  Overflow and mid-catch filter changes are unit-tested. Outbound deposits
  now own the extracted stack until the sixth tick and remain busy through
  tick ten. A vanished target drops the exact payload. The fresh/restart
  `create-logistics-frogport-deposit.txt` scenario confirms the empty chain
  before export, one delivered package after restarting in flight, and one
  11-emerald package dropped after breaking the target (SHA-256
  `F2ADFA18517A50866F5E68DAB795BEAF86228B092614CC40CAADF9FAF38BD5A4`).
  Frogport body, hinged head, length-quantized tongue, package and rigging
  display projection, approach anticipation, and catch/deposit effects are
  implemented. The fresh/restart `create-logistics-frogport-visual.txt` run
  on SHA-256 `443BD24B3C7F42734FA50A59D22AFA7956C3EA50E16560A871A8B7363C353B1F`
  observed the body/head, active tongue/package/rigging, exact 17-diamond
  delivery, restart reconstruction and removal cleanup. The actual client
  appearance and hover nameplate remain pending. Manual opening uses the released
  0.35-per-tick chase, 60-degree head and quarter-block tongue, with live managed
  menu validity observations tracking concurrent viewers. The fresh/restart
  `create-logistics-frogport-manual.txt` scenario passed on SHA-256
  `3BF2D03F4C7A592FA3B31937942980C4225B199440A30ED3A8CDB22504303036`:
  the lid stays open with two viewers, closes after the last viewer leaves,
  starts closed after restart and does not follow a replaced block. A short
  validity-poll grace period substitutes for an explicit menu-close callback;
  graphical opening is now covered by the real-client manual fixture. A baseline
  run on archive `166267324C32286C7011E62B0E959F269D265E25003B7684E5BA4A12F2F63661`
  observed zero interpolated head rotations; the fix uses transform interpolation
  for changed exterior head poses without restarting the interpolation clock while
  idle. The client fixture passed 59/59 against archive SHA-256
  `2B5F21AF3EDDFF82A04AC9DF8CF5E4F454B2A9ED5E70D9B1D38CEFF1AA467EFC`
  on shared server SHA-256
  `CD3038B8795A827A575E6396B0AC5FC0619CF63749AEB906537CDE48839AFBC4`.
  It measured intermediate rotations on two client ticks, one open and one close
  sound, skylight 15, tongue appearance/removal and closed state after restart.
  Report: `cache/fm70r/7b335b7dafff8a97b0eafc1fb8e4f02a/run-000001a2539d6069-5541f4f7ed8c4935af54d510f3044181/report.json`.
  The earlier candidate run measured three interpolated ticks but failed launcher
  shutdown; explicit disconnect before stop resolved that failure. The native
  inventory still uses the generic screen; two-player graphical behavior and
  the hover overlay remain open. Engineer's Goggles now have their release recipe, single-stack
  limit and head-slot equip behavior. Applying them to a Frogport retains the
  item, plays the gold equip sound and persists the goggles head model.
  `create-logistics-frogport-goggles.txt` passed fresh/restart on SHA-256
  `1D0BF8E3C483814BB8CA584FDBD0352B76721EBBCAEB3FD54734108EF860E807`:
  exact decoration, one retained item, head-slot equip, restart and display
  cleanup. The real-client `tests/client/create-logistics-frogport-goggles.txt`
  passed 73/73 with archive SHA-256
  `F498A02C39FE22B55ACF17CF5F86362BBDA7B084C432E1CD12ECADBD57CAC4FE`
  and integrated server SHA-256
  `D4F8CC0D5588B3630295DFABFFB4745D36017151F8CEB6546C1CAA3C490601AE`.
  The base, body and both head variants have extracted skylight 15 before
  and after restart, and removal leaves no displays. The five inspected
  captures show the textured base and decorated head; the equipped item is
  retained in the head slot but worn geometry still needs parity work.
  Report: `cache/70-frogport-integrated-v3/24ffeede08e3f30129ae2933b780589a/run-000001a244bff8ac-4aa075852c194f5a8f8795bd3a209a14/report.json`.
  The follow-up on the interpolated-head candidate (`bffbc0f754`) passed
  74/74, including an explicit client disconnect before shutdown. Archive
  SHA-256 `2B5F21AF3EDDFF82A04AC9DF8CF5E4F454B2A9ED5E70D9B1D38CEFF1AA467EFC`,
  server SHA-256 `D3D172F07430FB1FE6808051390D6EABCD240F173B1EDD4C3735A97906440C0D`.
  Report: `cache/g70n/60a25984d5fd4b26aee9291e5c6d3fcf/run-000001a253f075a4-ae3b5df62d0440e39db2ac4b42144500/report.json`
  (SHA-256 `051C9184525302A8B51CF790356920479E0B3826ABCA71B5617A9209712D3B9A`).
  The decorated model remains textured after restart and disappears on break;
  the worn item still floats above the head in the inventory preview.
  Shared hover overlay and actual worn model are separate checks.
  The new real-client `create-logistics-frogport-transport.txt` fixture passed
  131/131 on the same archive and server hashes as the 74-step goggles rerun.
  It links conveyors and places ports using real input, verifies deposit/catch
  sounds, catch particles, deposit package/rigging display identities, restarts
  during both animations, and delivers exactly one 17-diamond Depot package
  while retaining stone and the Origin-addressed gold package at the source.
  Report: `cache/t70n/9243991de26e2654d7acc3a432c655ce/run-000001a253f57eb0-7eedb9ad18a84423b1f64b83e43a1adc/report.json`
  (SHA-256 `D2B17371DA951C6744F4CC2C71C5DB8C6BC50D0675D288712C8AC59AC38F3BD6`).
  The four inspected captures show lit idle/open heads and tongues; however,
  the tongue appears to extend away from the target conveyor and the active
  package is not clearly visible. These captures do not establish released
  transport visual parity.
  Current-main visual candidate: `bba75b728c` cancels the Java 26.3 item
  display renderer's final Y-180 in the left rotation while retaining the
  block-center entity position. The generated cuboid item model uses
  `ItemDisplayContext.NONE`; `ItemTransform.NO_TRANSFORM` translates its [0,1]
  geometry by -0.5 on each axis before rendering, so an extra entity offset is
  incorrect. The fix keeps the released head hinge fixed and treats generated
  tongue models as root-centered rather than scaling the head's hinge offset.
  Unit tests cover four yaws and three pitches. The transport fixture measures
  the rendered bounds of the head, tongue, package and rigging. Both tongues
  extend toward the chain relative to their hinge anchors. The moving package
  and deposit rigging sample exterior light and extract at skylight 15.
  The revised 26.3 client fixture passed all 160 steps. It observed three
  interpolated sender head ticks and two receiver head ticks after restarting
  in each animation. The elevated captures show the lit package with rigging
  during deposit and without rigging during catch. After restart the head
  closes and the receiver delivers exactly one 17-diamond package. The sender
  keeps the Origin-addressed package and three stone. Fresh/restart headless
  visual, deposit and catch scenarios passed on the same Create archive.
  Archive SHA-256 `DFAFC45C0FD69D117F5BF380B4DAE2975D757181CEB843017DA4D4B5D0AD7EDA`,
  server SHA-256 `4ACA6B5F06A79B2579906421817DB629C198A95AB0ED4AF3A67BAE22F6B601F0`.
  Report: `target/client-runs/9243991de26e2654d7acc3a432c655ce/run-000001a2556f321c-9e68aa9e9de4499b9b140a849431fb98/report.json`
  (SHA-256 `7D2B3D8EDC16561E8AAC2AA4FA777D54D4C2C12C06AB6F72D4936FF985E961F6`).
  Chain packages now have independent transient body and rigging displays,
  with release loop/straight positioning, spring sway, and reversed rigging.
  Runtime identities follow packages between conveyors without changing the
  saved item. `create-logistics-chain-package-visual.txt` passed fresh/restart
  on SHA-256 `7A40DE1985373829E19A15DD045A4A1E0B60D9AC1B3BB056494A69F928ED1181`:
  one looping and one travelling package reconstructed after restart at their
  saved positions; delivery and removal cleared their respective displays.
  Body and rigging now interpolate their rotations over one tick. On source
  `af9aac6963fe05b260b54c7e020e0bf44b468ce4`, the real-client motion scenario
  passed 101/101, measuring distinct intermediate quaternions on 19/27 forward
  ticks and 26/27 reversed ticks for each model. Four inspected captures show
  the suspended package moving, reversing and returning on the default strand
  after restart; the exact 11-emerald payload survives. The three headless
  chain/package-visual/wrench scenarios also passed with the same staged archive.
  Archive SHA-256 `166267324C32286C7011E62B0E959F269D265E25003B7684E5BA4A12F2F63661`,
  server SHA-256 `EC5F0858B45AD27D0DCC2C3B827312F3072B04224063CCD8A92DE760089BD0A5`.
  Report: `cache/m70r/9527f4e888fb7a797235fa4fb68ab343/run-000001a2531432c3-6954a026c6644af1bc79588a64af6da4/report.json`.
  This verifies interpolated rotation and persistence, not exact release frame
  curves or the missing wheel/shaft geometry and scrolling UVs.
  The two directed chain strands and endpoint guards now project from the
  released tangent geometry. `create-logistics-chain-spans.txt` passed fresh
  and restart on SHA-256 `B838A8453C3D5C66C1B06AFDB05A6DD05494C4C69091F5004068B539EA896562`:
  two guards, two full and two fractional segments, exact tangent positions
  on reversal, reconstruction after restart and complete break cleanup.
  The generated pack contains the models and released guard texture. The
  guard is a cuboid approximation of the OBJ. The real-client fixture
  `tests/client/create-logistics-chain-spans.txt` passes 97/97 with archive
  SHA-256 `C1287D12E67D9BA186C6B9054B4C7F8ECF9E3A95F2221413AEEDF266208536DB`
  and integrated server `D4F8CC0D5588B3630295DFABFFB4745D36017151F8CEB6546C1CAA3C490601AE`.
  Both guards extract skylight 15 before and after restart and disappear
  with the strands on disconnection. Four inspected captures show textured
  frames and guard edges; the wheel/shaft OBJ geometry is missing and the
  guard is approximate. Exact geometry awaits the shared #926 path; UV
  scrolling and sloped real-client verification remain open.
  Report: `cache/70-chain-guard-light-v1/117cbd3ac0981a04d628c9b06cd0d70b/run-000001a244dc0e0f-4f5c352b5125470c9d648011cc7f050b/report.json`.
  Server-owned chain riding follows release strand and loop geometry, motor
  speed and direction, and releases on sneak, loss of a rideable item or link.
  `create-logistics-chain-riding.txt` passed fresh/restart on SHA-256
  `7B8F06DCD26E221DC2C413C53A3E9E87729572BE7E94471933FB11A687F159B7`:
  stationary catch-up, forward motion, reversal, sneak dismount, and remount
  after restart followed by dismount on item replacement. The extended scenario
  and chain regression pass on SHA-256
  `DD7C955EDA68D1DC5CD2B10E57E4883AAE5885BFFF2B35A8A4C58E5F91E0857E`:
  endpoint wrench mounting, stopped exposed-loop package placement at 0 degrees,
  exact package persistence, direct loop Frogport selection and delivery of
  eleven emeralds after restarting the motor, with target and delivery preserved
  after restart. The chain regression verifies strand removal, exact refund,
  package drop, repeated removal, and reconnection. The rider slice at
  `45b58cd70e852a28b4b6ed3c3002d6935074dc61` refreshes floating counters only for
  validated riders, accepts rideable items in either hand, and plays the release
  mount/dismount sound. The exact integrated archive SHA-256 is
  `B8F4C2D1E618ED75667775E067DF985C33D257F6A3287328CD015496AF87188C`, server
  `D3D172F07430FB1FE6808051390D6EABCD240F173B1EDD4C3735A97906440C0D`.
  Actual-client riding passed 105/105, including a 100-tick stationary window,
  forward/reverse travel, sneak and item-loss dismount, sounds and restart.
  The third-party rideable fixture passed 95/95 with Refined Storage archive
  `9DFB1F3DAB05B62B1B09240DEC108682AD9767A1A91928E3142E5F970110405F`:
  offhand wrench dispatch, disconnect, exact refund and restart retention.
  Four inspected captures show the chain, held tools, mount hint and disconnect
  feedback. Reports: `cache/r70r/72cb0b5612572f7173c67de44a63845b/run-000001a2536ce48e-662f2317df394b6aa7b1c6b3ac84ac59/report.json`
  and `cache/r70t/d35dfa2b76130b8710f7eb8c8db55195/run-000001a2536eab7c-100b50547742444994c46d3d47acde7f/report.json`.
  The ordinary-player floating differential control reports no differences
  against vanilla. Release skyhook pose/rendering and branch selection remain
  pending. Direct package removal now uses the clipped native use ray (#622)
  and exact player/block-entity transfers. Fresh/restart scenario
  `create-logistics-chain-pickup.txt` passed in `run/chain-pickup-70-v2`
  on SHA-256 `57D309CF73374C62DE3E1A2FD4E1B1696AAD3C0D21C65CD63DBD1EAB2044A358`:
  obstruction rejection, looping and travelling package retrieval, exact
  contents, replay rejection, occupied hand and full inventory overflow,
  including ground-item recovery after restart. The updated server scenario
  and real-client pickup fixture passed on engine `a7689bc090d8`, archive
  SHA-256 `8869A8E7E9C0D896B4724F5B1CF84322E18AA3D680B5A94943FCEB6F925495D2`.
  The 60/60 client run enabled player persistence, verified exact payload,
  item tooltip and restart, and showed the textured suspended package and
  its removal in four inspected screenshots. Report:
  `cache/70-chain-pickup-a768-client/be258a139adffe72ef05028608a68cfa/run-000001a243dc452f-ebf5aa3566bf4f1cba688c3f8ff19b69/report.json`.
  General custom inventory interoperability and remaining physical package
  actor hooks (#418) are still missing. No crash-atomic claim is made.
- Stock gameplay slice: 56 additional states (350/1,200 total), persisted
  network frequencies, tuned block items, linked Packager suppression of
  redstone packaging, live stock summaries and priority-based source allocation.
  The redstone requester consumes exact inventory quantities and writes addressed
  order fragments, with no debit on a strict shortage. The fresh/restart scenario
  requests 25 diamonds from two sources (12 + 13), tests power-15 link exclusion,
  and retains both fragments and the remaining five diamonds after restart.
  The guarded Stock Ticker cart and Redstone Requester editor support multiple
  item quantities and destination configuration. The player scenario verifies
  tuning and placing a ticker, keeper gating, exact multi-item packaging, and
  requester configuration surviving restart. The populated adjacent Blaze Burner
  opens the stock request cart and accepts shopping-list checkout; empty cages
  are not keepers. Clicking the keeper does not collect the payment register;
  clicking the ticker does. Stock editor and shop scenarios pass fresh/restart
  on SHA-256 `B62C140E842FA760C30DD27A09050E5F829157D587DA920FC211676C74B3A74D`.
  Seated keeper routing through #647 matches the released root-vehicle and
  unique adjacent ticker check. The real-client fixture passed 109/109 on
  `0a9a3da1ad`, archive SHA-256
  `9184D70065F1E5971CC57156BD59261B61DCB8E57A6D7947EB38B69C5B247D79`,
  server SHA-256 `AF5F6B6468D1A336AC8D1EFEFCB7A83BEAD5AED7A627A6C33B0A63DAB66E7D15`.
  Natural seating, cart, ambiguous fallback to vanilla trading, exact
  two-emerald checkout and two-diamond package, restart, raised ticker and
  ordinary trading after seat removal pass. Four captures inspected. Report:
  `cache/70-seated-keeper-client-v5/f111c2456193b016cae95b936d1e18e0/run-000001a25125474b-fbce9c583a0d4ae7b773c32bd365ff00/report.json`.
  Released Stock Ticker GUI and keeper visuals remain open.
  Stock categories retain ordered physical filter items, first-match allocation,
  per-player hidden categories, and exact refunds on replacement, removal and
  block break. Stale dialog actions are rejected; full inventories prevent filter
  removal/replacement rather than silently losing items. The category scenario
  verifies two-player isolation and restart. The fallback supports up to 64
  categories; typed rename and the released client GUI need client verification.
  Loaded-dimension stock sources share the same network, with dimension-qualified
  identities, priorities, order fragments and exact debit/rollback. A strict order
  of 25 fails with the Nether link disabled; enabling it produces 12 Overworld
  and 13 Nether diamonds, leaving five in the Nether across restart. No chunk
  is force-loaded; the in-process refund queue is not crash-durable. These three
  new scenarios passed on SHA-256
  `5616E4C013F8B1F100D91BF01EBD048641EED6EE3CBF6D463F59997DDBCE0BAC`.
  A normally placed Stock Link records its owner; the two-player lock scenario
  verifies owner-only lock controls, stale-cart denial, unmodified stock on
  rejection, working automation while locked, and owner unlock after restart.
  Adjacent populated Blaze Burners project the released logistics hat model:
  one display per burner regardless of adjacent ticker count, none on empty
  cages, cleanup on removal and reconstruction after restart.
  Fresh/restart `create-logistics-keeper-hat.txt` passes (baseline fails all five
  presence assertions); the generated resource pack contains the hat model,
  parent and textures. The real-client baseline passed display counts but
  screenshots exposed a floating hat beside the burner. Corrected the model
  origin for the implicit item-renderer Y(180) and retained the brim facing.
  At `9b6048e87d` the Create unit suite passed 434/434, strict Clippy and
  packaging passed, and the revised real-client fixture passed 50/50.
  Four screenshots show centered hats with opposite facings, restart
  reconstruction and removal; each live display samples skylight 15.
  Archive SHA-256 `88C9D06460FBC1D60C30253B1C61485C8C02EBC4659B3B8B4D1F34F226B68587`,
  compatible server `AF5F6B6468D1A336AC8D1EFEFCB7A83BEAD5AED7A627A6C33B0A63DAB66E7D15`.
  Report: `cache/70-keeper-hat-landing-client-v1/31c245cf65ff97bc44fbfea7b7d06399/run-000001a251a68523-cbb6a0a02db5458a8ece21cab1dc8199/report.json`.
  Fresh/restart headless regression also passed (`run/70-keeper-hat-landing-v1/scenario.log`).
  Released head bob, heat-render override, dynamic tracking and fullbright
  hat lighting remain open; this verifies stationary alignment and lifecycle.
  The Redstone Requester exposes its saved success flag to native comparators
  (#349), invalidating neighbors when the flag changes. The stock scenario checks
  zero on strict shortage, 15 on success, persistence and normal comparator
  replacement after restart, and zero on the falling edge, on archive SHA-256
  `09E84A60997F6E731E46E7C56099CD553804F559B58A6588CD98F716BD7A1559`.
  Packager and Re-Packager comparator queries now follow the released
  `PackagerBlock` and `PackagerItemHandler`: strength 15 during either animation
  or while holding a package, otherwise zero. Frogports and all dyed Postboxes
  read their 18 non-stackable package slots using the released inventory-fill
  formula; a package in a catch/deposit animation is counted only if it is
  actually in a slot. Both families invalidate comparators on committed changes
  through the shared callback. Expanded packager, packager-output and ports
  scenarios passed fresh and after restart on archive SHA-256
  `73D8D9F69DC615A604B0DB2593EA0299A91DBD0C6246B43F3861F1E115D1E210`
  with cached server `18db4d6bd2b4`. The root workspace gate also passed.
  Rebased comparator revision `035575ae9` passed the full workspace gate
  and all four fresh/restart scenarios (packager, packager-output, ports,
  stock) on engine cache `357c113fa37b`, archive SHA-256
  `37095B893419DA91ECA497FC560ED821C0B9DB3CBBB81D73AC9B36E2114EAB06`.
  Initial real-client lamp scenario passed 59/59; inspected screenshots
  confirm both lamps off/on/on after restart/off after extraction.
  The requester comparator fixture subsequently passed 76/76 on candidate
  `18ae139738`, Create archive SHA-256
  `FFE60F72B2682D6EBF7DF665D154D1289C2A2D6E6C5B2D347F6E31B6F54991F5`,
  server SHA-256 `1B140467A09DFFDF768731423EC4A4481CC257FC8F396E231A118199E0078829`.
  Report: `cache/70-current-requester-comparator-client-v1/9a111988451a50df8b94afccb665c72c/run-000001a250f22b79-551084a690084607827dffa4d9a07a5f/report.json`.
  Four inspected captures show the comparator, dust and lamp off on shortage,
  lit after success and restart, and off when input is removed. Both packages
  are visible after success and restart. Extended model-presence checks remain
  pending; this does not establish full release rendering parity.
  Remaining work: released GUI visuals, generic shared inventory identity,
  and extended graphical comparator model-presence checks. Seated keeper
  interaction has the separate acceptance evidence above.
  The shopping-list hotbar fixture passed 67/67 with persisted player data on
  candidate `18ae139738` (same archive/server hashes as the requester fixture
  above). Report: `cache/70-current-shop-hotbar-client-v1/a31a3b1f4cd2c8db5b273d7b801b1d43/run-000001a250f64858-3bba5791cea14becb940e3d6424ac183/report.json`.
  Exact single-list reuse, quantity three, two emeralds and eight source
  diamonds survived restart; both captures show the added-to-list action bar
  and correct hotbar items. The real-client checkout fixture also passes
  88/88 on the same frozen candidate, including insufficient payment, stale
  stock, exact payment from two slots (five custom emeralds untouched), a
  two-diamond Depot package, six diamonds retained, and restart-safe payment
  collection. All four screenshots show the corresponding action-bar messages,
  retained inventory and dispatched package. Report:
  `cache/70-current-shop-checkout-client-v1/a9033aad67ae20646d078324ff8ce9c6/run-000001a2510985a1-33af021f0a0f4f4290f9e7f37036e5d6/report.json`.
  The full released shop UI remains open.
- Factory/network slice: 48 additional states (398/1,200 logistics states).
  Save-global membership, ownership, locking and promise records; multi-network
  ingredient planning and complete block-entity snapshot CAS on package publication.
  The fresh/restart factory scenario verifies a shortage leaves both sources untouched,
  a successful request consumes two iron and three gold, and the persisted diamond
  promise clears on arrival. The stock scenario also passes on Pumpkin 5e706851.
  Verified artifact SHA-256 `1D225F6CC22A75FCBEDBB5F217B1F5D4ED93AE38FC857445524ABC10784B56F3`;
  225 unit tests and strict Clippy. Factory setup in this scenario uses command
  NBT, not player placement. The fixture now sets both sides of each ingredient
  connection while ticks are frozen so reconciliation cannot delete an incomplete
  connection. Inventory observations retain their shared baseline while at least
  one sampled Packager remains loaded; removal, unload or retargeting of the last
  observer discards the baseline. The extended fresh/restart scenario verifies
  that stock inserted while the sole observer is absent does not clear an existing
  promise when the Packager returns, whereas the next live increase clears it.
  The original Stock Link remains tuned throughout. The old archive fails exactly
  the retained-promise assertion (`run/70-observation-baseline-retain-link-v6/scenario.log`);
  all checks pass on rebased archive SHA-256
  `DDA669AB8AFADA902A259FEFC5F6374D1CBC7F56AE1A44CB8AF350EB790DBEB9`
  with cached server `18db4d6bd2b4` (`run/70-observation-rebased-retain-link-v7/scenario.log`).
  The rebased root workspace gate passed, including the observer lifecycle unit test.
  The real-client stock-baselines fixture passes 82/82 on Create archive
  `743DBEA33AE29990213E8FF49B9BFEE4CBD34AD6FB99D700727E931BD046AD7E`
  and server `AF5F6B6468D1A336AC8D1EFEFCB7A83BEAD5AED7A627A6C33B0A63DAB66E7D15`.
  It verifies the promised count survives restart and stock insertion while
  the observer is absent, the next live arrival clears it, and the centered
  diamond filter resolves with exterior skylight before and after restart.
  All three screenshots inspected: visible packages, turquoise promised
  paths before restart and green satisfied paths in the subsequent captures.
  Report: `cache/70-stock-baselines-aligned-client-v3/537815b22dd5f1b95d2d5aecb52d93d6/run-000001a251558028-898b43d5e4e7402d8f5f8b2be061e2e9/report.json`.
- Factory panel lifecycle and restocking: survival tuning/placement into individual
  slots, reciprocal ingredient links, sneak-wrench removal and loaded-peer cleanup.
  The editor scenario consumes three tuned items, retains both connection ends on
  restart and returns exactly two gauge items while removing two panels. The restock
  scenario requests seven diamonds into a destination with three, preserves the
  local promise across restart, and clears it on actual package delivery; removing
  the destination chest retains restocker mode and marks it waiting. Verified package
  SHA-256 `1B285FFDE548BC5B39152472A949E3CA7FBD73C407EB3012CE43FFE755A0FA9F`.
  225 unit tests and strict Clippy. Normal survival multi-panel breaking is now
  covered by `create-logistics-factory-break.txt` (SHA-256
  `7029B277A781BB419ADE7BDC5511574D0B9F51810CFC2DFC92ED4E5D296FFB3D`):
  a pickaxe break returns exactly two gauge items, clears the loaded peer's
  incoming connection, and both results survive restart. The wrench cycles all
  four outgoing arrow bend modes, preserving connections and the selected mode
  across restart (`create-logistics-factory-arrow.txt`, SHA-256
  `7DBFD1BE084EA2F984B45AEC5FBD3D3DF73E301928549D11E56BDF13A0F37AE6`). Display
  Links now participate in the same factory support connections as Redstone Links.
  The ordered reciprocal links, passive powered state, restart, manual unlink and
  destruction of either endpoint pass `create-logistics-factory-display-link.txt`
  (SHA-256 `5FDFCD19F7D54EE6CD51B6DCCAFB73CB460AA515B6A0EF1309566817066F216D`).
  `logistics_factory::linked_gauge_status` exposes ordered exact filter stacks,
  quantities, demand, promises, satisfaction and release status colors to #71;
  display formatting and official-client verification remain separate. Unloaded-peer
  cleanup, exact graphical crafting UI, exact indicator animation
  and exact promise accounting across aliased inventories/unloads remain pending.
  The Factory Gauge editor consumes the merged #1017 live crafting discovery
  interface. It applies the released centered 3x3 arrangement including empty
  slots, exact ingredient quantities and recipe output count. The guarded
  activation/deactivation and stale source-filter rejection are covered by
  `create-logistics-factory-crafting.txt`: two oak planks are ordered for
  four sticks, positions 1 and 4 persist across restart, and the addressed
  package carries the sparse recipe context. The changed-crate gate passed
  415 tests; server artifact SHA-256
  `34C9DDA98D3D60F1370AB0584C4877ABAD9B42FA1DCD6233E54A16516908F09C`,
  rebased Create archive `736C2CF53B5BF705F4759FE2E418B2C31EAD9C34C0296C4511656C4AE8BC64EA`.
  The rebased server scenario passed all 23 checks; the real-client fixture
  passed 66/66 steps with four inspected captures showing the activation button,
  centered two-plank layout and output four, persistence on restart, and
  deactivation. Report:
  `cache/70-factory-crafting-client-v4/ff65e19aa450d2d12cbd91ef907076c1/run-000001a2442a9a29-b85485b0c4c140d08f5c7fef2862be8a/report.json`.
  The editor uses a textual grid; the exact released item-grid screen and dark
  world models visible behind the dialog remain open.
  Factory Gauge satisfaction now plays both released confirmation sounds at
  their configured volume and pitch, only on a positive-demand false-to-true
  storage transition after the state commit. Fresh/restart
  `create-logistics-factory-confirmation.txt` passed on SHA-256
  `A90CDA1D6972C6E3BF36657B6711A184A3724D1627E1838833E75C485FE4375B`;
  the baseline failed all four sound assertions while its storage assertions
  passed. No replay during stable satisfaction or restart. The real-client
  fixture passed 64/64 on archive SHA-256
  `9807B8EEF3143E64BD2635C3E9D5D15A7C67BB0EAFADD6540A25B44E2E1F84E4`
  (including the Packager lighting candidate) and server SHA-256
  `4FBA2053C7D7B48E41E124110F4ECC912F4A4EA54609C68750EE5E67381E1945`.
  It observed one of each released sound event across restart, then a second
  of each after replenishment. Report:
  `cache/70-factory-confirmation-current-v2/1637e724582aef57469140570290f082/run-000001a24464f02c-66fe06845173459e8f4bd1b9683d148e/report.json`.
  Subjective pitch/volume comparison and the visibly dark machine bodies
  remain outside this sound-event acceptance.
  The editor now exposes the released promise expiration range (never, 30 seconds,
  1–30 minutes) and force-clearing of exact-filter network and local promises.
  Fresh/restart `create-logistics-factory-promises.txt` passed on SHA-256
  `E0BCE8C0AEF08C86654FEE25EAAE23D8FAFE434E6A5D34268109A786E5CC2CEC`:
  real dialog actions persist the expiry selection, clear the network promise
  without debiting stock again, clear local promises while preserving a
  component-distinct item, and survive a second restart.
  Gauge reset and bulk support-link disconnection also pass the fresh/restart
  `create-logistics-factory-reset.txt` scenario on SHA-256
  `832AD7EFBC5224CBEBED1315E2EB9A05BA22F1A28ED9F542333D99FAEC4637DE`.
  Reset clears the selected slot's configuration and loaded reciprocal links,
  retaining its network identity and the other active slots. Bulk support
  disconnection preserves ingredient connections and target amount. Ingredient
  and redstone/display links now reconcile every 40 ticks: loaded peers with a
  missing or nonreciprocal panel are pruned, while links to unloaded peers are
  retained. Support blocks reconcile their reverse links on load and while
  loaded. Fresh/restart `create-logistics-factory-reconcile.txt` passed on
  debug package SHA-256 `ED99372FF5BA147BCFD5AF035D4BD2F893D3ACCFA73963369D72AB26D3306D3C`
  using the cached server `4b37bb0e192b` (`run/70-factory-reconcile-v4/scenario.log`):
  stale ingredient and support references are removed, valid reciprocal links
  survive restart, and stale support-side references are pruned on reload. The
  fixture does not unload a peer chunk, so runtime retention of the unloaded
  sentinel remains unverified.
  The relocation dialog moves a configured panel to an empty slot of an existing
  matching gauge on the same surface. It retains the exact filter, frequency,
  recipe settings and loaded reciprocal ingredient/support links, removes the
  old block when the last slot moves, and emits the released copper break sound.
  Fresh/restart `create-logistics-factory-relocation.txt` passed on SHA-256
  `E912E0D18CA130DBEA31A756B38FA87C02534DEB88BBC010B1D0ACD63DFC1B96`,
  including occupied-slot rejection, in-block and cross-block moves, preserved
  neighboring panel and empty player inventory. Moves involving unloaded peers
  are rejected; placement against an empty vanilla support face needs #622.
  Separate guarded block writes are not a durable multi-block transaction.
  Individual panel models, active/passive and restocker variants, red/white
  bulbs and exact filter item projections are implemented. The fresh/restart
  `create-logistics-factory-visual.txt` log (`run/70-factory-visual-first`)
  records the expected display entities, east/west mounting and cleanup on
  wrench removal and support destruction, using artifact SHA-256
  `AD6545FE2469090569F7BAEE69E4858DFCE796A9308E7E2869512A7C4AA8B9AA`.
  Connection displays now use the release half-block routes, automatic obstacle
  avoidance, four locked bend modes, ingredient status tints and redstone/display
  support styles. The fresh/restart `create-logistics-factory-connection-visual.txt`
  scenario passes route counts, real wrench input, support tints, persistence and
  removal cleanup (`run/70-factory-connection-visual-v2`, SHA-256
  `6A27206868B17507BA8C924B630CF81053E9B79E7F3F9D6E422F7C29826974BB`). The generated
  resource pack contains all twelve tinted item definitions, their models and both
  release textures. Explicit model aliases are needed because the host does not
  follow dependencies of object-valued display parts. Ingredient requests now
  pulse each path independently from the consolidated exact-item availability
  check, with the released success/failure colors, height and exponential
  decay. Fresh/restart `create-logistics-factory-pulse.txt` passes on SHA-256
  `806EFF9635467C83342E173319C0A19D6061AB5963B02F6D1CCA8F26A398E897`:
  sufficient and insufficient inputs pulse simultaneously without a partial
  debit, then return to the base tint and reconstruct without a stale pulse.
  Ingredient paths now select the release's eight-frame animated connection
  texture at its two-tick frame rate only while the address, network, satisfaction
  and redstone states allow the renderer to scroll. Support links and dotted
  display paths remain static. The eight explicit animated line/arrow aliases
  now keep all directional models and the animated PNG in the generated pack.
  Fresh/restart pulse regression with reciprocal links and an exact frozen
  tick passes (`run/70-factory-pulse-assets-v2`, SHA-256
  `9833F9D536F566D7A001C83785D21809222A4DEAB78E6046E9F0761244B9D687`).
  The current generated pack includes all eight animated models and the
  released animated PNG (byte-identical SHA-256
  `14057BEC518A17D744C9260D7BE6241FC3D1B889A534FBF0923094C925EE560B`),
  with semantically identical interpolation and two-tick metadata (#1383).
  The real-client projection fix cancels the Minecraft 26.3 item renderer's
  extra Y(180) and illuminates only transient exterior display stacks.
  All mounts/slots are unit-checked against the released inset center.
  The integrated logistics candidate passed 55/55 client steps on archive
  `743DBEA33AE29990213E8FF49B9BFEE4CBD34AD6FB99D700727E931BD046AD7E`
  and server `AF5F6B6468D1A336AC8D1EFEFCB7A83BEAD5AED7A627A6C33B0A63DAB66E7D15`:
  six bodies/filters at skylight 15, unchanged stored filter, centered icons,
  aligned paths and blue/white-red/blue feedback in three inspected screenshots.
  Report: `cache/70-factory-aligned-client-v1/1f1430ea852efbbef787f7c0ca48783b/run-000001a2514237b7-a6f8162479754c45b7ced2fa0ff868c4/report.json`.
  The isolated Factory Gauge landing candidate, based on `d39856e897`,
  independently passed 434/434 Create unit tests, all-target Clippy,
  packaging, the pulse/visual/connection-visual fresh-and-restart bot
  scenarios, and 55/55 real-client steps with identical inspected
  idle/peak/decay appearances. Archive SHA-256
  `0BD15242136BC4D176810D527343A796FD30BB2175FA22325231D5556BB1D531`;
  same compatible server as above. Report:
  `cache/70-factory-landing-client-v1/1f1430ea852efbbef787f7c0ca48783b/run-000001a2514f0a8c-57061b319417462183d21c05499c31a5/report.json`.
  Additive bulb glow, dynamic shapes and exact UV cadence remain open.
  Global table and stock observation performance need improvement; no crash-atomic claim.
- Stock identity/cache slice: canonical vanilla double-chest identity for summaries,
  request allocation, restock exclusion and observation; save-global decoded network
  cache and per-tick factory stock summary sharing. Fresh/restart alias scenario:
  a strict order of 25 from 20 diamonds is rejected without debit; order of 15
  produces one 15-item package and leaves five after restart. Factory, restock,
  stock editor and stock scenarios also passed. Package SHA-256
  `CA290591F5ABBE78BE977ADA3F8A46044BEAC2342AB884EE0F80900A11102E36`.
  Other shared inventories, exact arrival events and local multi-gauge promises
  still require work. Loaded cross-dimensional stock access is implemented above.
- Factory redstone support: reciprocal gauge/link connections, satisfied-gauge
  transmit power and receiver-driven pause, with persistent connections. The
  survival-placement scenario verifies signal 15 and receiver pause, restart,
  stock removal returning both signals to zero, and loaded-peer cleanup on break.
  The factory editor scenario also passes on the rebased package (SHA-256
  `0AA84635177E4351277377CB12C22444C632477C756366D9EA3153664833805E`).
  Real-client rendering, unloaded-peer cleanup and other mounting orientations
  still need verification.
- Table cloth and shop programming: 38 additional states (436/1,200 logistics
  states), all 19 release cloths, horizontal placement assistance, four display
  items with complete components, stock-cart programming, relative ticker
  target and owner, and a stock-limited shopping basket. Owners select currency
  by clicking with an item and adjust its independent 1–100 quantity using
  an empty-hand sneak-use dialog. Shop price tags now project the released
  top or side model depending on the adjacent cloth or supporting face, and
  display the configured currency stack. The fresh/restart
  `create-logistics-price-tag.txt` scenario passed on artifact
  `225A9587F68066941094B3ED9BDE58AE79D195FC9D554EAD39308EF42CC1E82A`:
  occlusion changes, exact currency replacement, restart reconstruction and
  removal cleanup. The generated resource pack contains both released models
  and their texture. Currency selection and the managed quantity editor now
  require the released value-box hit region, including facing and occlusion.
  A four-facing unit test and the fresh/restart price-tag and shop scenarios
  passed on debug package SHA-256
  `C8FC98AFFAC18AD5AD4D5FA1BE2B93B693C136A08A51765FD896E8D37CF9F5B1`
  with cached server `4b37bb0e192b` (runs `70-price-hit-v1` and
  `70-shop-hit-v1`): off-tag currency clicks do not change the price,
  exposed and occluded tags accept the correct hit, and checkout retains
  exact payment and stock conservation across restart. The released hold
  gesture and quantity overlay remain pending. The real-client price-tag
  scenario passed all 60 steps with the diagnostic server SHA-256
  `2AC95A4CE1250F315A6117F264A0566C05ADA5783B593A100CC0847BD094F98A`,
  Create archive `EE1A44FF48655F9A80616E0FAF036A96FE2F4A2B67F63DAD5CB20CBFEA9D9D00`
  and companion `B025220BF53C5B8558FBCEB23B5876BE216E3B6CD70CA7C2225440E87474F9AC`
  (report under `cache/70-price-client-v6`). Owner-targeted currency changes,
  off-tag rejection, held item conservation and restart reconstruction passed.
  Screenshots confirm top and side price items and the diamond display; the
  oversized carrier selection outline remains a visual gap. This run precedes
  the hotbar basket changes.
  The hotbar basket now reuses the selected list or the last list in the
  hotbar, removes other copies in the same guarded transaction and preserves
  the inventory on rejected additions. Fresh/restart
  `create-logistics-shop-hotbar.txt` passed twice, including distinct duplicate
  list preimages, selected-list precedence, last-slot precedence and rejected
  out-of-stock additions (`run/70-shop-hotbar-v2/scenario.log`). The final
  inventory retained one list with three purchases and two emeralds; the
  source retained eight diamonds. Development archive SHA-256
  `0323D71AE56D6660E8B986931E9B3874E345BFA2F2DAC064B78984CA127D991C`,
  server `ECFF736CBA07F9BE8B2AA6CFB2F9491F477FA0D6A5B695EBFEDCDDE2E1E6D442`.
  Rebased root workspace gate passed (20d19966b); the corresponding real-client
  `create-logistics-shop-hotbar.txt` reached a valid cloth click on both the
  diagnostic server and shared cached server, but the guarded compare rejected
  it. The v4 HUD explicitly says "Shopping list changed; try again"; no
  currency was lost. Both harness runs disable player-data saving, which the
  host's durable block/player compare requires. Tracked by #1517; v5 report
  under `cache/70-shop-hotbar-client-v5` uses Create archive SHA-256
  `5E5E73E6D62AEE24E982CB39C22889E7AE2ECBA5FDAAE3343C9AD3C90232A874`
  and the same shared server as above. No graphical basket or restart pass
  until the harness persistence opt-in is available.
  Creating a basket does not debit currency
  or withdraw stock. Checkout uses the #306 atomic player-slot/ticker
  transaction, with exact component payments, a 27-slot persistent register
  and addressed strict stock dispatch. The player and register commit together;
  separate source inventories and packagers use in-process compensation, not a
  cross-chunk crash journal. If publication cannot be fully retracted, the
  payment is retained rather than permitting a free partial shipment. Payment
  collection leaves overflow in the register instead of dropping it.
  The 27-slot register now also accepts and extracts items through hopper
  callbacks, and direct Create belt/funnel/chute transport can feed logistics
  inventories. Chutes and funnels extract only inbound packages from ports.
  `create-logistics-register-automation.txt` passed before/after restart on
  artifact `203183C607F0BC31B08F5915BE4027B40E45F95972906082B95AD8A9126ABB0A`:
  seven gold ingots and thirteen emeralds through separate hopper/chute
  registers, direct chute unpacking of seventeen diamonds, and a Postbox
  retaining then releasing its exact nine-lapis package on address change.
  Dedicated `create-logistics-belt-funnel.txt` fresh/restart validation passed
  on the same artifact: belt endpoint delivered seven gold ingots, upward
  normal funnel admitted thirteen emeralds, and an extracting belt funnel
  moved the Postbox's complete seventeen-diamond package onto a Depot.
  The belt and normal funnel were placed by the bot; the extracting funnel
  was set to the released pushing state by command. Visual parity is pending.
  Both `create-logistics-shop.txt` and `create-logistics-table.txt` passed
  fresh-world and restart checks on artifact
  `3BC73D45E322890A4ED3686B440633D0D55F6CF5FC1B80B8D17B7A9F0B5A4701`.
  The shop scenario also verifies stale-click rejection and currency replacement
  without changing the price or consuming the held currency.

- Crafting, stonecutting and block loot follow the missing IDs above. The palette pass includes
  recipes whose ingredients, tags and results resolve today. Optional cross-mod inputs still
  depend on the appropriate registrations and conditions.
- Remaining Create serializers and paths include custom filling, general fluid emptying,
  schematic copying, Toolbox dyeing, and machine or item variants of deployment, pressing,
  mixing, compacting, item application, sequenced assembly and mechanical crafting.
- Furnace, Blast Furnace, Smoker, Campfire and Smithing data still need their missing Create item
  registrations and optional ingredient checks.

## Deferred

Palette models use a fixed variant and retain their seams ([issue #28](https://github.com/devmogged/moddedMC-rust/issues/28)).
Other visual parity includes exact
particles and sounds, advancement triggers, animation timing and stock outlines. Track timing,
stress flicker and detailed item-display offsets sit behind the survival paths above.

Sail dyes are tracked in [issue #14](https://github.com/devmogged/moddedMC-rust/issues/14).
Linked Crafter casing textures are tracked in [issue #15](https://github.com/devmogged/moddedMC-rust/issues/15).
The Rotation Speed Controller's stationary cog bracket follows both controller axes and reloads with the cogwheel. Its real-client check is pending. [Issue #20](https://github.com/devmogged/moddedMC-rust/issues/20)
Chain casing mining hardness is tracked in [issue #21](https://github.com/devmogged/moddedMC-rust/issues/21).
Andesite Tunnel flap animation and Brass Tunnel textures are tracked in [issue #25](https://github.com/devmogged/moddedMC-rust/issues/25)
and [issue #26](https://github.com/devmogged/moddedMC-rust/issues/26).
Stationary Drill cracks and hit sounds are tracked in [issue #27](https://github.com/devmogged/moddedMC-rust/issues/27).
`setblock` rejects both values of the Glass Fluid Pipe's Create-only `alt` property.
Ordinary placement and block predicates work. [Issue #233](https://github.com/devmogged/moddedMC-rust/issues/233)
