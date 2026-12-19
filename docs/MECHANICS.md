# Mechanics checklist

The mechanics bar on the [progress chart](https://devmogged.github.io/moddedMC-rust/#progress) counts the ticked boxes under each port. A port turns green (done) on its own once every box here is ticked and the chart's content bar is full. Tick a box only when the mechanic is on `main` and its scenarios pass; add a box when you find a mechanic the list is missing. Each heading must match the port's name in `docs/BACKLOG.md`.

## Alex's Caves
- [ ] [Candy terrain transitions](../tests/scenarios/alexscaves-candy-terrain-transitions.txt) implement 2.0.2 Frosted Chocolate conversion below a full occluding cover, preserving frosting and full fluid exceptions, Ice Cream support states, Candy Cane Pole tip connections, and exterior liquid support for an upward-facing dry Gummy Ring. The native case covers the corrected cover predicate, marked payments and cold reload. The [real Java client case](../tests/client/alexscaves-candy-terrain-transitions.txt) also verifies the released multipart pole models before and after restart when the original art is supplied locally. Original art is not bundled. Soda retained inside a Gummy Ring needs a custom-fluid-bearing state in the host and is not implemented here. Client color or drip effects and the separately falling Frostmint actor are out of scope.
- [ ] [Licoroot cultivation](../tests/scenarios/alexscaves-licoroot-cultivation.txt): bonemeal-only growth into a 9–19-block trunk, oriented corkscrews and dry terminal vines, with release chocolate-family substrate and an unobstructed trunk/canopy. The native Survival case grew a trunk at least nine blocks high after paying bone meal, found horizontal roots and dry terminal vines, and preserved the blocked or incorrect-soil sprouts. High random tick speed did not grow the young sprout. The [stock Java case](../tests/client/alexscaves-licoroot-cultivation.txt) also spends a real sprout and bone meal, then shows the trunk, lateral canopy and hanging vine tips with the normal released art. The full horizontal orientation, terrain replacement, submerged vines and biome generation remain open.
- [ ] [Caramel Cube lifecycle](../tests/scenarios/alexscaves-caramel-cube-lifecycle.txt) implements the 2.0.2 size profiles and logical offspring in place of vanilla slime splitting. The Windows native case on the prior Candy development package verified the registered egg, a size-2 parent at 16 current/max health, its credited fatal hit, exactly two logical size-1 children with 10 current/max health, and both returning unchanged after normal restart. The independent patch retains those exact Caramel source and fixture bytes; unrelated Candy work is excluded. Grounded and aquatic goal parity, smallest-only loot, inherited child flags, visuals, and the timed Melted Caramel actor are not established by this case. Natural spawning stays review-only (weight 40, group 2–3, charge 0.9/budget 0.15; no importer/SDK support for the density cost). Cohort rollback is not crash-atomic.
- [x] [Caramel Cube hit-spill](../tests/scenarios/alexscaves-caramel-cube-melted-combat.txt): accepted damage spawns size-scaled Melted Caramel, slows living non-Cube contact, and clears unsupported or expired puddles. The native case compares equal movement inputs, exact large-puddle expiry and support loss; the [stock Java case](../tests/client/alexscaves-caramel-cube-melted-combat.txt) sees the original-textured puddles and the same bare floor after expiry. Original Forge alpha fade and natural density remain unverified.
- [x] Magnetic Caves generation: Galena strata, Galena Iron Ore, Neodymium deposits, Metal Swarf
- [x] Magnets: Azure and Scarlet magnet fields and range, Magnetic Activators
- [x] [Magnetizing potions](../tests/scenarios/alexscaves-magnetizing-potion.txt): brew Awkward with a Ferrouslime Ball, extend with redstone, and become susceptible to powered magnet fields after drinking. The [real Java case](../tests/client/alexscaves-magnetizing-potion.txt) checks paid stand clicks, the potion name and field-driven player motion. The original HUD icon is present when the local 2.0.2 release art is supplied.
- [x] [Splash Magnetizing and Ferrouslime immunity](../tests/scenarios/alexscaves-magnetizing-delivery.txt): brew with gunpowder and throw the potion; ordinary mobs can be affected, but a Ferrouslime rejects it.
- [x] [Lingering Magnetizing](../tests/scenarios/alexscaves-magnetizing-delivery.txt): brew the cloud form from the splash bottle with Dragon's Breath and confer the effect from its area.
- [x] [Tipped Arrows of Magnetizing](../tests/scenarios/alexscaves-magnetizing-delivery.txt): craft the arrows and confer the effect on hit.
- [ ] Magnetizing effect arcs when the effect starts and at the released interval.
- [ ] Show the actual Magnetizing effect and duration on stock potion and tipped-arrow tooltips. The stock potion shows its correct name but currently reports no effects.
- [x] Galena, Neodymium and Scrap Metal crafting, cooking and storage blocks
- [x] Cave Maps charting their cave biome
- [x] Ferrocave location and generation
- [x] Construction blocks, stairs, slabs and walls for all six caves
- [x] [Cave Codex acquisition](../tests/scenarios/alexscaves-underground-cabins.txt) from a cabin tablet and paper, translation and biome research after restart
- [x] [Cave Compendium](../tests/scenarios/alexscaves-cave-compendium.txt) reading, navigation and per-player research unlocks (#3613)
- [x] Breeding for seven dinosaur species, six regular clutches and [hatchling commands](../tests/scenarios/alexscaves-dinosaur-pet.txt) (#3600)
- [ ] Primordial Caves generation and creatures. [Flytraps](../tests/scenarios/alexscaves-biome-patches.txt) generate on dirt. Mixed double-height ground cover remains open.
- [x] [Ordinary wild Tremorsaurus hunt](../tests/scenarios/alexscaves-tremorsaurus-wild-hunt.txt): distinct egg-spawned adults roar and bite a Grottoceratops, shake and throw a Subterranodon, and acquire and damage an ordinary nearby Survival player while leaving a Creative witness unharmed. The [stock Java case](../tests/client/alexscaves-tremorsaurus-wild-hunt.txt) verifies both prey lose health, plays all three original cues, and shows the native carrier bodies. Original models and jaw animation, natural spawning, and broader roar/recoil behavior remain unverified.
- [x] [Fiddlehead growth and ordinary Grottoceratops grazing](../tests/scenarios/alexscaves-grottoceratops-forage.txt): the paired Curly Fern grows on grass when its upper cell is clear, while the blocked moss control stays unchanged. A Grottoceratops chews the fern back to a Fiddlehead, plays the original graze cue and heals without leaving an upper block. The [stock Java case](../tests/client/alexscaves-grottoceratops-forage-defense.txt) sees both plant forms. Unobstructed moss growth, original foliage culling and natural distribution remain unverified.
- [x] [Ordinary Grottoceratops herd defence](../tests/scenarios/alexscaves-grottoceratops-herd-defense.txt): after a real Survival hit, the provoked adult attacks and a separate unstruck adult of the same logical kind approaches. The native case retains a separate Relicheirus carrier and the floor control. The [stock Java case](../tests/client/alexscaves-grottoceratops-forage-defense.txt) shows the Ravager carrier, plays the released attack cue and confirms damage in both directions. The original body and tail animation, natural herd behaviour and universal anger remain unverified.
- [ ] Wild Tremorsaurus acquisition: a paid Serene Salad advances taming only during the original Stunned window; the full Primitive Club strike-to-Stunned-to-tame route remains unverified.
- [x] Radiation and the Hazmat suit
- [x] [Ordinary Gammaroach ram, defensive cloud and paid Spelunkie truce](../tests/scenarios/alexscaves-gammaroach-survival.txt): an irradiated Survival target took a real ram; retaliation made a shrinking cloud that re-applied within the aged center but not its old edge after a cold load. The [stock Java case](../tests/client/alexscaves-gammaroach-survival.txt) heard both original cues, observed actual Irradiated, and spent one Spelunkie. The native fed bit preserves that paid state across restart; the original Forge model and spray particle geometry are not reproduced.
- [x] [Dark-floor Gammaroach access in naturally generated Toxic Caves](../tests/scenarios/alexscaves-gammaroach-natural.txt): the lit floor did not produce the mob; changing to a dark floor produced the logical Gammaroach without summoning an actor or overriding the biome. The exact long-run group distribution remains unmeasured.
- [ ] Gammaroach bribe feedback emits the original eight Spelunkie crumbs at the mouth when the payment succeeds.
- [x] Gammaroach cooperative Enemy cargo: seek a nearby Enemy away from the prey, mount and nick it with one point of cactus damage, retain the roach's steering, and release its passenger at melee reach or on goal stop.
  The [native case](../tests/scenarios/alexscaves-gammaroach-cooperative-carry.txt) uses the irradiated-prey route and verifies the same eligible cargo during travel, release at reach and on goal stop. The [stock Java case](../tests/client/alexscaves-gammaroach-cooperative-carry.txt) uses real Survival retaliation and verifies that the chosen Enemy rides and comes off. The [native cold-load case](../tests/scenarios/alexscaves-gammaroach-cargo-reload.txt) also lets an already saved passenger go when its hunt no longer exists, without repeating pickup damage. Stock irradiation-driven induction and the original carrier model are not verified.
- [ ] Acid contact armor attenuation, corrosion and related effects
- [ ] Purple Soda resets accumulated fall distance on living contact
- [ ] Toxic Caves generation and nuclear machines. [Underweed](../tests/scenarios/alexscaves-biome-patches.txt) grows on Radrock and breaks when support is removed.
- [x] [Raycat radiation aid](../tests/scenarios/alexscaves-raycat-radiation-transfer.txt): after the two released waits and charge, a tamed Raycat chooses its irradiated owner over a nearer creature; a wild Raycat ignores the player and clears the eligible cow's dose. Absorption lowers an existing amplifier by one without restarting its duration, heals the cat, and allows its separate irradiation healing pulse. The reduced dose and native pet health survive ordinary restart; [stock Java](../tests/client/alexscaves-raycat-radiation-transfer.txt) hears the original absorb sound and displays the native cat carrier and irradiated HUD.
- [ ] Raycat's original absorption-beam presentation and posture transitions. Mid-charge target disappearance and recapture were not verified by the radiation-aid scenarios.
- [ ] Geothermal vent neighbor-derived smoke state
- [ ] Geothermal vent Radon bottling
- [ ] Toxic Caves acid mixing and adjacent corrosion
  The [combined reaction](../tests/scenarios/alexscaves-acid-mix-corrosion.txt) checks that water conversion does not suppress horizontal corrosion and that barrel facing is retained.
- [ ] Marine Snow restoration and Abyssal shell support
  [Native](../tests/scenarios/alexscaves-abyssal-shell-restoration.txt) and [real-client](../tests/client/alexscaves-abyssal-shell-restoration.txt) cases passed on Windows, including dry refusal, source and separately isolated waterlogged-fence revival, exact marked hand debit, four-to-five mussel growth, cold reconnect, and loss of backing. The graphical run used the pinned local 2.0.2 release assets; it does not verify that the package bundles those assets. Random coral duplication, natural mussel growth and the growth visual event are separate.
- [ ] Abyssal Chasm generation and creatures
  The [natural Trench and Ruins case](../tests/scenarios/alexscaves-abyssal-trench-ruins.txt) locates the two unloaded structures, checks source water and a Muck floor, swims into the trench in Survival, and opens, deposits into and reopens a naturally generated Rusty Barrel across restart. It does not place the terrain or barrel, or prefill the loot. The [real Java client case](../tests/client/alexscaves-abyssal-trench-ruins.txt) shows the flooded terrain, the Rusty Barrel model and loot screen with the local 2.0.2 release art, and the shift-moved item in the same menu after reconnect. The large ruins need four original Alex's Caves 2.0.2 templates supplied locally at `data/alexscaves/structure/abyssal_ruins_{0,1,2,3}.nbt`; the port validates their decompressed bytes and does not ship the templates. The separate [deferred-loot case](../tests/scenarios/alexscaves-abyssal-ruins-loot.txt) compares the exact inventories of two deliberately seeded barrels. Cross-chunk wall coating, additional ruin variants, natural Mine Guardian spawning and its attack lifecycle, Submarine markers, and the Muck-dependent configured-feature Deep One Ruins remain unverified.
  [Lanternfish](../tests/scenarios/alexscaves-lanternfish-baitball.txt): on the afde11fc host (Pumpkin 627586cc), all three marked fish moved from the higher daytime band to the lower midnight band; the isolated control stayed in its own enclosure. Natural spawning, client poses and exact daylight transitions remain open. [Tripodfish](../tests/scenarios/alexscaves-tripodfish-escape.txt): a marked fish took one damage and escaped the original position in water. Perch dimensions are implemented but not verified in game; the original path scorer and client pose are not claimed.
- [ ] Mine Guardian: Ruins-only spawning, physical anchor and tether, underwater scan and chase, and timed detonation with the Mob terrain rules. Original Forge model, chain rendering, and blast effects are distinct client requirements.
  The [native lifecycle](../tests/scenarios/alexscaves-mine-guardian-lifecycle.txt) uses the release egg to prove its submerged anchor and the same tether after restart, a Creative negative, and a real Survival chase and detonation. With mob griefing disabled, the stone and water remain; with it enabled, the nearby dry panel breaks while protected bedrock, water and a waterlogged fence remain. [Stock Java](../tests/client/alexscaves-mine-guardian-survival.txt) shows the Guardian carrier before the attack and the same intact pool with reduced Survival health after it. Natural Ruins-only entry, exact original art, chain and blast effects stay open.
- [ ] Abyssal diving equipment and Muck
  The Windows [Drowned gear checkpoint](../tests/scenarios/alexscaves-drowned-diving-gear.txt) forced the 2.0.2 rolls and verified all four pieces and the factory marker through a restart. A second Drowned that had been stripped remained without diving gear after reloading in the Chasm; a pre-equipped Drowned, a logical Deep One sharing the native carrier, and a Plains Drowned kept their separate controls. The release default is a separate 20% roll per slot for otherwise unarmored Drowned; the case does not measure natural spawn or drop rates. The host's marked-item drop override preserves the stack when its base 50% roll succeeds; the original slot-based drop's wear and Looting behavior are not ported by that override. The native [Helmet refill](../tests/scenarios/alexscaves-diving-helmet-refill.txt) case passed for a non-mounted player's worn helmet, dry reserve, submerged countdown, and dry eyes over wet feet. The [real Java client case](../tests/client/alexscaves-abyssal-diving.txt) verified Survival equip, the released item art and Water Breathing icon, depletion below the waterline, the same marked helmet after reconnect, and a fresh reserve on surfacing. The native [Muck footing](../tests/scenarios/alexscaves-muck-diving-boots.txt) case passed with a vanilla stone gravity control, a 13/16 landing for an ordinary mob, full height for Diving Boots and native Drowned, and a return to 13/16 when the same mob switched to iron boots. This does not verify contact momentum, Forge swim speed, mounted refill, or original worn armor geometry.
- [ ] Abyssal Altar offerings and Deep One barter
  The [offering checkpoint](../tests/scenarios/alexscaves-abyssal-altar-escrow.txt) targets one physical item, retained components, ordinary restart and withdrawal. The [close-range barter checkpoint](../tests/scenarios/alexscaves-deep-one-altar-barter.txt) uses the exact logical Mage and a separate rejected gold offering. The [loaded approach checkpoint](../tests/scenarios/alexscaves-deep-one-altar-approach.txt) adds native path selection within a 64-block offer index and guards against closer non-payment and farther valid payment. On the 8e491381 host (Pumpkin e9605e87), a marked Deep One crossed the room, claimed the nearer Pearl and returned clay; the closer Gold and farther Pearl remained untouched. This is not a claim about current-host chunk-load discovery. Unloaded POIs, saved target memory, full amphibious and Mage movement parity, original animations and crash recovery remain open. [Donor progression](../tests/scenarios/alexscaves-deep-one-donor-credit.txt) stages journaled settlement credit, accepted player-hit penalties, and proactive hostile player selection. The afde11fc host proved donor credits survived ordinary restart, the visiting UUID did not advance the donor, and attributed Thorns was ignored while normal hits crossed the Stalking and Aggressive bands. Actual proactive attacks, lethal penalties, occupied reward overflow, friendly reactions beyond the action bar and cross-dimension behavior are not verified.
- [ ] Deep One combat: ordinary amphibious pursuit and timed scratches and bites, Knight charged tridents, and Mage spell attacks.
- [ ] Sea Staff: hand-specific Water Bolt casts and splash, target seeking, Triple Splash, Bouncing Bolt, Enveloping Bubble and Seapairing.
  The [Triple Splash](../tests/scenarios/alexscaves-sea-staff-triple-splash.txt), [submerged Seapairing](../tests/scenarios/alexscaves-sea-staff-wet-repair.txt) and [stock Java](../tests/client/alexscaves-sea-staff-enchantments.txt) scenarios verify that a marked Survival staff pays one durability for three real native Water Bolts and that the selected marked Seapairing staff stays worn on land but repairs in water without repairing a separate unenchanted offhand staff. The unenchanted casting control remains covered; Water Bolt splash uses the original mob-projectile damage class. Target seeking, bouncing and Bubbled are still unregistered for the Sea Staff; rain and bubble-column repairs, ordinary enchantment acquisition and the original projectile renderer were not verified.
  [Soak Seeking and Bouncing Bolt](../tests/scenarios/alexscaves-sea-staff-arcing.txt) now use the release enchantments. The [Survival anvil and cast](../tests/client/alexscaves-sea-staff-arc-progression.txt) refuses a Bouncing Bolt book on Triple Splash without charging the player, then spends the book and three levels on a marked Soak Seeking III staff. One cast costs one durability and can strike a second target after a wall impact without hitting an allied target or chaining again. These cases do not establish random book or table rolls, Enveloping Bubble, or the original Water Bolt renderer.
- [x] Magic Conch: charged conch summons a temporary Deep One escort that inherits the caller's combat target, with Charting Call, Lasting Morale and Taxing Bellow.
  The [ordinary escort](../tests/scenarios/alexscaves-magic-conch-escort.txt) charges one durability, transfers the caller's target, and summons the released 3/2/1 on a dry or flooded floor. The [enchanted native case](../tests/scenarios/alexscaves-magic-conch-enchantments.txt) reaches 4/3/1 at Charting IV, keeps the Morale II escort and cooldown active past 1200 ticks, then tests cold retention and expiry. Taxing clears wear on the marked item and applies the two-point faction cost once per successful call, not on a short or cooldown-blocked attempt. [Stock Java](../tests/client/alexscaves-magic-conch-enchantments.txt) pays for the cast and a compatible Taxing Bellow anvil result (35 to 32 levels and the book consumed), with Unbreaking and Mending separately refused without payment. A zero authored optional-spawn bound means no extra escort here; the original random stream, natural enchantment acquisition and original Forge models were not verified.
- [ ] Bubbled: suppresses dry air recovery, drains signed air through the native breathing cycle, honors breathing exemptions, and changes the vertical movement of aquatic mobs. The Mage's self-cast and the Sea Staff's Enveloping Bubble depend on this behavior.
- [ ] Forlorn Hollows generation and creatures. [Underweed and brown mushrooms](../tests/scenarios/alexscaves-biome-patches.txt) generate and survive restart.
- [ ] Forsaken combat: timed melee and carried prey, grounded leaps, long-range and area sonic attacks, and shadow healing. The authored [Survival combat](../tests/scenarios/alexscaves-forsaken-survival-combat.txt), [line-of-sight](../tests/scenarios/alexscaves-forsaken-sonic.txt) and [sonic counter](../tests/scenarios/alexscaves-forsaken-sonic-counter.txt) cases establish melee damage, healing and its lit control, and the different single and area damage. A Survival player's sword finishing hit yielded 11 Pure Darkness from the original 7–12 drop pool. The [real Java check](../tests/client/alexscaves-forsaken-sonic.txt) hears the original screech and loses health only after the line of sight opens. It shows the native Warden carrier, not the original model, shadow render or sonic particles. Natural combat movement, the full original non-player prey set, and all original damage tolerances remain open.
  The [grounded pursuit and prey scenario](../tests/scenarios/alexscaves-forsaken-grounded-leap.txt) covers an actual leap across a gap in navigation, a healthy nearer bat excluded while an ordinary cow becomes quarry, the released idle leap sound with no nearby prey, and a real 28-block drop followed by landing at all 250 health (227 with the old carrier behavior). The local landing search and eight-candidate quarry probe do not establish every original rough-terrain or prey case.
  In [stock Java](../tests/client/alexscaves-forsaken-grounded-leap.txt), the same native carrier reaches the Survival player's opposite platform while the gap remains intact, and the client hears the original leap. The afterward Spectator overlook shows the stock Warden carrier on that platform, not the original Forge leap animation or model.
- [ ] Underzealot procession: capture appropriate prey, gather at a viable site, pray as a group, convert a Gloomoth into a Watcher or a Vesper into a Forsaken. The Forlorn Hollows Underzealot and Vesper pools have release spawn costs; the encounter cases above do not establish natural progression.
  The [native procession](../tests/scenarios/alexscaves-underzealot-procession.txt) observes real carried prey, checks that a solo Underzealot cannot complete the ritual, and checks both replacements in separate courtyards: Gloomoth to one Watcher, Vesper to one Forsaken. It does not establish recruitment and burrowing over natural rough terrain, organic spawn rates, or original Forge animation, particles, and looping chant pitch.
  [Stock Java](../tests/client/alexscaves-underzealot-procession.txt) sees the captive and its Watcher replacement on native carriers, hears the original chant and both conversion sounds, and confirms a former follower hurts the exposed Survival player (20 to 12 health) after the pack releases its movement goal.
  The authored actors are not evidence of natural population. In the 2.0.2 Forlorn Hollows biome, the Underzealot (weight 100, one per group) and Corrodent (90, three to four) each use charge 0.4 / energy budget 0.1. Vesper (60, two to three) uses 0.25 / 0.1. The Gloomoth is a separate ambient entry (20, four) with no spawn charge. The costly rules need native spawn cost accounting before admission; weights alone do not substitute for it.
- [ ] Underzealot ambush and escape: burial, re-emergence, obstacle recovery, light-source breaking, and door interaction.
- [x] Underzealot sacrifice advancement: award the original criterion to nearby players who witness the completed transformation.
  The [native scenario](../tests/scenarios/alexscaves-underzealot-procession.txt) withholds the original criterion from an observer of an incomplete ritual and from an out-of-range player, then awards it to the nearby observer after a real transformation. The [field progression scenario](../tests/scenarios/alexscaves-forlorn-player-progression.txt) checks cave entry, inventory milestones, and actual kills of the registered Underzealot, Watcher and Forsaken with a same-carrier vanilla refusal and a cold reopen.
- [ ] Alex's Caves root advancement: enter an actual Underground Cabin. The native location predicate currently cannot resolve the procedural structure, so a generic location tick must not grant it.
- [ ] Forlorn advancement presentation: render the original Citadel icons and layered advancement art.
- [ ] Candy Cavity generation and creatures
- [x] [Natural Candy Cavity cake terrain](../tests/scenarios/alexscaves-cake-cave-terrain.txt): the released cave profile carves stepped frosting and chocolate strata, cellular rock-candy roads and Purple Soda source basins. At seed 12345 the native case locates the cave before its chunk is loaded and verifies the air, strata, road and source again after restart. The [stock Java case](../tests/client/alexscaves-cake-cave-terrain.txt) walks the generated plateau in Survival and shows the road and basin with the local 2.0.2 art. Fluid flow, other road colors and seeds, biome features and Licowitch Tower placement and loot remain unverified.
- [x] [Natural Donut Arch and paid harvest](../tests/scenarios/alexscaves-donut-arch.txt): released dough, frosting and rock-candy sprinkles form the ring in a naturally generated Candy Cavity. Seed 12345 verifies separated materials and keeps the rock inside the ring, then pays one shovel durability to mine one Dough Block in Survival and keeps the pickup and exact cut after restart. The [stock Java case](../tests/client/alexscaves-donut-arch.txt) repeats the paid harvest and shows the original local art on the exposed frosting and sprinkles. Other orientations and frosting variants were not independently sampled in game.
- [ ] Natural upright and sideways Soda Bottle landmarks: seat the full rotated released Sugar Glass shapes across chunk boundaries and convert their markers to Purple Soda sources. The candidate is not ready: live loaded outer chunks have not reproduced the full template.
  [Far-first and cold native generation](../tests/scenarios/alexscaves-soda-bottle-prepared-far-first.txt) preserves the seated rotated shell and Purple Soda sources in the sampled cells. In [the actual Java case](../tests/client/alexscaves-soda-bottle-prepared.txt), two ordinary paid Survival pick actions open a natural sideways Bottle; the distinct upright interior is observed in Spectator. Complete exterior geometry in all rotations and Survival entry to an upright Bottle remain unverified.
- [x] [Gumbeeper's ordinary six-shot magazine and close-range scatter](../tests/scenarios/alexscaves-gumbeeper-duel.txt): opaque cover blocks the shot, an exposed Survival target takes damage, and the same marked Gumbeeper keeps its partly spent magazine across restart. Once empty, it approaches a real nearby target, primes, bursts into the original 15–19 gumballs and leaves the nearby stone intact. The [stock Java case](../tests/client/alexscaves-gumbeeper-duel.txt) sees the live carrier hit and hears both cues, then records 17 real gumballs and their colored sprite displays. Natural spawning, lightning charge, manual ignition and the original Forge body/animations were not verified.
- [x] [Ordinary unpossessed Caniac pursuit, wolf avoidance and trench lunge](../tests/scenarios/alexscaves-caniac-encounter.txt): native Survival proves retreat from a nearby wolf, a Creative player taking no damage and separate close Survival damage. Across a four-block trench the [stock Java case](../tests/client/alexscaves-caniac-encounter.txt) observes the same Caniac on the far side and player health dropping from 100 to 83 with fall damage disabled.
- [ ] Caniac original client model, spinning-arm and lunge animation, and exact random/hand timing. Stock currently shows the native Zombie carrier.
- [ ] Natural Candy Cavity Caniac encounters: solitary monster spawns at release weight 100, with local spawn charge 1.1 and energy budget 0.3.
- [ ] [Candicorn owner defence](../tests/scenarios/alexscaves-candicorn-owner-defense.txt): the 2.0.2 adult unmounted Candicorn stabs its owner's close target and charges across an open aisle. Native Survival measured extra damage on the close target, a fixed-direction approach at the long target, and damage to a distinct bystander the player never struck. The [stock Java case](../tests/client/alexscaves-candicorn-owner-defense.txt) repeats the long charge and collateral damage while the actual owner keeps all health and position. In the paired native control the old carrier hurt the owner (20 to 12.64 health), whereas the registered-owner check keeps all 20 health without stopping the target or collateral hits. Wild parental defence, Licowitch possession, the original wide eye-plane wall cancellation, and Forge visuals remain open.
- [ ] Candicorn riding and charge meter: saddle and ride a tamed Candicorn, accelerate with forward input, spend the full meter on a direction-locked charge, and clear the charge and meter when the rider leaves.
- [x] [Sugar Staff ordinary casts](../tests/scenarios/alexscaves-sugar-staff-casts.txt): spend durability to orbit three Peppermints or, when crouching on loaded ground, create a Hex. Native Survival verifies contact, owner and exterior controls, cooldown, the stronger Hex finish, and expiry. The [stock Java case](../tests/client/alexscaves-sugar-staff-casts.txt) pays for both casts, hears both released cues and sees the orbiting Peppermints and ground Hex. The enchantment variants and full original renderer are separate.
- [ ] Sugar Staff enchantments: Multiple Mint, Peppermint Punting and Seekcandy change the Peppermint cast; Humungous Hex and Spell Lasting increase Hex size and lifetime.
  The [native enchantment scenario](../tests/scenarios/alexscaves-sugar-staff-enchantments.txt) pays for five orbiting mints, a bouncing forward fan, a far Seekcandy hit with an untouched control, and a larger Hex surviving restart. The [stock Java scenario](../tests/client/alexscaves-sugar-staff-enchantments.txt) exercises all five applied enchantments with the ordinary resource-pack representation. Original visual-shape targeting through unusual blocks, whole enchantment acquisition paths, stacked modifier combinations, and Forge shaders remain unverified.
- [ ] Licowitch combat and spellcasting: throw potions, cast related Peppermint and Hex spells, and summon or possess Candy Cavity creatures with the original friendly-fire rules.
  The [native combat case](../tests/scenarios/alexscaves-licowitch-combat.txt) witnesses three live mints, a moving Hex, a hurt Survival player and an untouched ordinary Witch. A genuine owned summon survives a cold restart and is removed when its caster dies. The [stock Java case](../tests/client/alexscaves-licowitch-combat.txt) hears the original mint cast and sees its native display sprites. Original Forge presentation, exact intermittent animation recovery, and every minion's independent attack profile are not established here.
- [ ] Licowitch Hunger splash: aim a real thrown splash potion carrying Hunger V (1800 source ticks, diluted on impact), at a visible target inside ten blocks that does not already have Hunger. Use the six-tick throw windup and 100-tick cooldown.
- [ ] Licowitch combat teleport: after 200 ticks of pursuit, check reach on the original 100–139 tick cadence and use the animated relocation when its target cannot be reached. Keep idle teleport behavior separate.
- [ ] Natural Licowitch Tower generation, encounters and progression loot, including the separate secret chest.
  The [native tower case](../tests/scenarios/alexscaves-licowitch-tower.txt) finds the naturally generated 2.0.2 structure before its chunk loads, verifies all five ordinary containers and the separate hidden chest across the footprint, and spends three axe durability opening an intact ceiling below the hidden room. The player keeps the correctly bound Candy Cavity tablet after a cold restart, and a neighboring unopened container still has its own deferred loot. Other rotations and exact foundation draw order are not witnessed here. The [stock Java case](../tests/client/alexscaves-licowitch-tower.txt) confirms the three paid Survival cuts, the secret room and inventory, and persistence on reconnect.
- [ ] Licowitch Tower's authored placement exclusion: eight chunks from the Donut Arch, Soda Bottle, Gingerbread Town and Licowitch Tower set tag. The native manifest omits this rule; the effect of that tag literal in the released 1.20.1/Forge singleton-holder codec has not been witnessed in an original world.
- [ ] Licowitch Tower population rules: the room-local spawn override weighs Licowitches 70 and Witches 30. In the release's internal vertical band, their extra admission rolls are 1-in-2 and 1-in-4 respectively, and each has a separate nearby cap of four within its 32-block query box.
- [ ] Idle Licowitch use of a Conversion Crucible: find and remember a suitable crucible, enter witch mode, and toss and process actual ingredients.
- [ ] Magnetic Caves creatures and their AI
- [ ] Grounded natural spawns in Magnetic and Toxic Caves
- [ ] Tremorzilla and the other boss creatures
- [ ] Client parity: models, animations, sounds, particles. The [dynamic sign trial](PORT-IMPORT.md#check-dynamic-signs) checks both woods and all four mounts. The 26.3 client exercised both Pewen editors.
- [ ] Drivable Submarine: underwater steering and floodlight, with Diving Helmet reserve refreshing for submerged passengers.
- [ ] Hullbreaker: examines submerged glowing prey before hunting, with timed bite and bash. The [native light checkpoint](../tests/scenarios/alexscaves-hullbreaker-light-combat.txt) uses an unlit control and a real newly glowing Survival diver; illuminators on Submarines, original terrain breaking, delayed death, the linked body and rendering, and natural spawning remain open.
  The [real Java client checkpoint](../tests/client/alexscaves-hullbreaker-light-combat.txt) verifies that the player is not immediately attacked, later takes live damage, and hears the original attack sound. The visual witness is the native Guardian carrier.
- [ ] Enigmatic Engine: assemble an original Submarine from the central Engine, twenty tagged copper blocks and the six-block Depth Glass front.
  The [Survival assembly case](../tests/scenarios/alexscaves-submarine-engine-assembly.txt) rejects an incorrect block, places the last Depth Glass from the real hand, boards the assembled hull and finds one hull after restart. It does not seed or summon the vehicle. Natural wrecks are separate and remain open.
- [ ] Submarine maintenance: repair damage with copper, wax with honeycomb, scrape wax or oxidation with an axe, and handle original hull damage and aging.
  The [native helm case](../tests/scenarios/alexscaves-submarine-helm.txt) proves paid repair of a critical hull plus submerged reserve, thrust, commanded descent and restart. The [predator case](../tests/scenarios/alexscaves-submarine-predator.txt) toggles the occupied Submarine's actual lights instead of giving the diver Glowing, and observes the original Hullbreaker hunt.

## Alex's Mobs
- [x] Crow, raccoon and mimic octopus
- [x] Gazelle, roadrunner and rattlesnake: spawning, AI, food, retaliation, loot
- [x] Void worm summoning, linked segments and splitting
- [x] Bone serpent segments, swimming and leaps
- [x] Spawn configuration and biome overrides
- [x] Release food predicates and follow-food goals for 44 species, including live tag changes
- [x] Release swimming movement for eight species, including Stradpole navigation (#3597)
- [x] Same-species births and juvenile persistence for 43 species, including [Seal pups](../tests/client/alexs-mobs-seal-pup.txt) (#3598)
- [x] [Juvenile escape](../tests/client/alexs-mobs-juvenile-escape.txt) on eight species, including raccoons and anacondas (#3609)
- [ ] Remaining overworld species
- [ ] Aquatic species
- [ ] Nether species
- [ ] End species
- [ ] Breeding and offspring
- [ ] Equipment and special items
- [x] [Animal Dictionary](../tests/client/alex-guides.txt) index, species pages and navigation (#3613)
- [ ] Client parity: models, animations, sounds

## Chunky
- [x] Generate a radius of chunks with saved progress and restart
- [x] Start across dimensions with `/chunky start *`, guard each checkpoint during confirmation and enforce `radius-limit` in `port-chunky/.chunky.properties`
- [x] Toggle generation error logging with `/chunky debug errors`
- [x] Release shapes and patterns
- [x] Automatic resume and progress display
- [x] Map export
- [x] Trimming saved chunks

## Corpse
- [x] Corpse on death holding the player's inventory
- [x] Durable expiry, access rules and moderator history
- [x] Release poses
- [x] Retained inventory
- [x] Buoyancy and both void settings
- [x] Real-client checks

## Create
- [x] Create processing outputs roll each member of a chance stack independently, including Tesla charging and a New Age energiser scaling the rolled count by the paid input stack.
  The [three-machine Survival case](../tests/client/create-processing-unit-rolls.txt) checks the press pickup, paid Tesla and energiser depots, preserved result data and collection.
- [x] The mechanical press, Tesla Coil and energiser deliver recipe outputs with their custom data, explicit glint overrides, removed components and released enchantment tooltip policy intact.
- [ ] The mechanical press, Tesla Coil and energiser choose recipes by actual input-stack components, including exact and selected-component predicates, and leave rejected inputs and energy untouched.
- [x] Crushing wheels crush living entities
- [x] Crushing wheels transfer outputs directly into a Basin at their release output position and retain the unpaid amount when it is full.
  - Downward output: [full Basin and cold restart](../tests/scenarios/create-crusher-to-basin.txt) and [stock Java collection](../tests/client/create-crusher-to-basin.txt). The same native case verifies horizontal output reaches the forward-and-down Basin, not the one directly below.
- [x] Crushing wheels return a processed input stack?s crafting remainder once alongside its recipe products.
  - The [Survival recycling case](../tests/scenarios/create-crushing-container-return.txt) returns the empty bucket with magma and iron nuggets from the shipped lava-bucket recipe. The full depot keeps all three outputs pending across restart, then pays once.
- [x] A piston-mounted Dropper refills its last stackable sample from matching carried cargo and pays one item to each admitted adjacent receiver it visits, without spilling at a full receiver.
  The [three-boot native route](../tests/scenarios/create-mounted-dispensing.txt) keeps the matching exemplar and ignores a differently marked stack, preserves one paid receiver across a stop mid-run, resumes paying each later Barrel once, and returns without paying any twice. The [stock Survival route](../tests/client/create-mounted-dispensing.txt) loads the private slot and shared Chest through their actual screens and opens a receiving Barrel after reconnecting.
- [x] A piston-mounted Dispenser uses the ordinary ejection path for a wooden hoe, including its last nonstackable copy and the copy's item components.
  The same native and stock routes observe one actual tool and the released dispense sound; a settled restart leaves the tool present and the private slot empty.
- [x] A piston-mounted Dispenser can place a paid water bucket in the faced cell and keep its empty return in the same private slot. It can draw water from a waterlogged slab. A blocked wrapped placement ejects the filled bucket without stripping its components.
  The [native cases](../tests/scenarios/create-mounted-container-dispensing.txt) distinguish the dry slab, solid refusal and paid water source, and verify the registered Create Honey bucket places a source and returns an empty bucket too. The [stock Survival case](../tests/client/create-mounted-container-dispensing.txt) loads the bucket through the original menu, hears the dispense sound, and collects the empty bucket after reconnecting.
- [x] A piston-mounted Dispenser fills a glass bottle from water without draining the source. The result uses its private inventory first, then carried storage, then ejects when both refuse.
  The [native cases](../tests/scenarios/create-mounted-container-dispensing.txt) preserve a waterlogged slab and the last bottle sample, and show exactly one water potion taking each return path. The [stock Survival case](../tests/client/create-mounted-container-dispensing.txt) recovers the water potion from the original Dispenser menu after reconnecting.
- [ ] Mounted Dispensers dispatch the released specialized and wrapped item actions and handle any returned items.
- [ ] A moving Dispenser harvests a full bee nest or hive with a glass bottle, releases the occupants without assigning a player as the raider, and routes the honey bottle.
- [x] A contraption can settle an ordinary non-waterloggable block into a non-colliding fluid cell, using the release's disassembly rules.
  The [native cases](../tests/scenarios/create-contraption-liquid-landing.txt) land paid piston cargo in water and pulley cargo in lava, distinguish source-water logging from flowing water, and leave a wet chest unchanged. The [stock Survival case](../tests/client/create-contraption-liquid-landing.txt) recovers all 12 marked ingots after reconnecting.
- [ ] Mounted Dropper and Dispenser visits on rotating bodies and train carriages use their transformed facing and the released pickup and output behavior.
- [ ] Match released mounted Dispenser assembly when native redstone already set the Dispenser's triggered state.
- [x] Deployers act as a native survival player
- [x] Sequenced assembly matches the complete starting stack and the Deployer tool, and preserves the declared workpiece components alongside assembly progress.
  [Native survival and restart](../tests/scenarios/assembly-workpieces.txt) · [Stock Java Survival](../tests/client/assembly-workpieces.txt).
- [ ] A sequenced assembly with an empty declared result pool consumes the completed workpiece without emitting a replacement.
- [x] Kinetics: shafts, cogs, gearboxes, motors
  - [Hand Crank effort](../tests/scenarios/create-hand-crank-grip.txt): the interacting Extendo Grip turns the crank without charging exhaustion. Holding it only in the unused hand still charges the ordinary cost.
- [x] Belts and item processing (press, mixer, millstone, saw, fans). [Spouts and drains](../tests/scenarios/create-bottling.txt) fill and empty honey bottles, turn dirt into grass and make sweet rolls with Create alone.
- [x] An Item Drain uses a matching emptying recipe before a held fluid handler; without a recipe it drains at most one bucket per item and waits if that full amount will not fit.
  The [Survival client](../tests/client/held-fluid-plans.txt) compares an explicit emptying recipe with a capped pitcher. The [native case](../tests/scenarios/held-fluid-plans.txt) waits at 999 mB of space, pays at 1,000, then checks the tank again after restart.
- [x] An Item Drain gives its matching pulling belt funnel priority, retaining containers while that outlet refuses; without it, an adjacent Basin can accept the output directly.
  - The [cold native case](../tests/scenarios/create-item-drain-routed-containers.txt) confirms powered refusal, one chest payout after unpower, and one Basin payout when the funnel is absent. The [stock Java case](../tests/client/create-item-drain-routed-containers.txt) collects the Basin bottle and opens the paid chest.
- [x] A Basin sends item outputs to a lower adjacent Basin via its open side outlet. A full receiver leaves the output upstream until it has room.
  The [Survival case](../tests/scenarios/create-basin-routing-below.txt) checks a blocked passage, a full receiver across restart, and a single transfer when a slot opens. The [Java client case](../tests/client/create-basin-routing-below.txt) collects the alloy from the lower Basin.
- [x] A Basin sends each produced liquid batch to the lower adjacent Basin only when that entire batch fits. Later batches stay queued separately.
  The [Survival case](../tests/scenarios/create-basin-fluid-routing-below.txt) follows separate 125 mB batches of Crafts & Additions bioethanol across a restart. The [Java client case](../tests/client/create-basin-fluid-routing-below.txt) collects a full bucket after the final batch fits.
- [x] A Basin sends item outputs to a lower adjacent Depot via its open side outlet. An occupied Depot leaves the output upstream.
  The [Survival case](../tests/scenarios/create-basin-routing-depot.txt) keeps both the marked Depot item and the unpaid Basin output across restart. The [stock Java case](../tests/client/create-basin-routing-depot.txt) collects one alloy from the Depot.
- [x] A player can choose or disable a Basin's horizontal outlet with a Wrench. An obstructed preferred outlet falls back and is restored when the obstruction clears.
  The [cold Survival case](../tests/scenarios/create-basin-wrench-outlet.txt) routes one paid alloy, preserves a disabled face across restart, and restores the preferred route when an obstruction clears. The [stock Java case](../tests/client/create-basin-wrench-outlet.txt) selects and disables the west outlet.
- [x] A Basin sends item outputs to a lower Belt. An occupied segment or a belt moving toward the Basin keeps the output upstream.
  The [cold Survival case](../tests/scenarios/create-basin-routing-belt.txt) preserves both items across restart and runs the paid alloy to a Depot. The [direction case](../tests/scenarios/create-basin-belt-opposing.txt) confirms that a belt moving toward the outlet refuses the result until it stops. The [stock Java case](../tests/client/create-basin-routing-belt.txt) builds the belt, powers it, and collects the alloy.
- [x] Item batches paid through an open Basin outlet wait in a separate queue. If every outlet closes, the pending batches are released as items.
  The [cold Survival case](../tests/scenarios/create-basin-item-overflow.txt) preserves two independent paid batches until a Depot has room. The [native close case](../tests/scenarios/create-basin-item-overflow-eject.txt) also exercises an outlet with a saved queue but no remembered runtime route. The [stock Java case](../tests/client/create-basin-item-overflow.txt) collects the queued alloy from the Depot.
- [x] A funnel in the horizontal Basin outlet blocks delivery to the lower Depot only when it faces in the outlet direction. Other orientations allow paid output to reach the Depot without using the funnel as its destination.
  The [cold Survival case](../tests/scenarios/create-basin-funnel-aperture.txt) rejects a parallel outlet, preserves the paid queue and occupied Depot across restart, and releases one alloy after clearing the Depot. The [stock Java case](../tests/client/create-basin-funnel-aperture.txt) picks up that single visible output.
- [x] A belt below a funnel-occupied Basin outlet uses direct-input rules: it must be moving and not moving back toward the Basin.
  The [cold Survival case](../tests/scenarios/create-basin-funnel-covered-belt.txt) holds one paid alloy upstream while stopped and delivers it after power. The [stock Java case](../tests/client/create-basin-funnel-covered-belt.txt) builds the line and collects the single rendered alloy.
- [x] A compatible funnel above a lower Basin allows both item and fluid outputs through; the receiving Basin still refuses an item without room or a liquid batch that cannot fully fit.
  The [cold Survival case](../tests/scenarios/create-basin-funnel-feed.txt) pays and preserves one alloy and one 125 mB bioethanol batch independently. The [stock Java case](../tests/client/create-basin-funnel-feed.txt) collects the alloy and filled bucket from the same covered Basin.
- [x] A Basin feeds paid item batches into a lower Create Crafts & Additions Rolling Mill, leaving only the unaccepted portion upstream.
  The [cold Survival case](../tests/scenarios/create-basin-rolling-mill.txt) preserves an older refused alloy, delivers only the amount that fits across restart, and rolls the remainder when the player empties the mill. The [stock Java case](../tests/client/create-basin-rolling-mill.txt) collects four brass rods from a covered line.
- [x] A Basin sends paid items into a compatible lower Chute; an occupied chute leaves later results upstream until it can accept them.
  The [cold Survival case](../tests/scenarios/create-basin-native-chute.txt) preserves two paid alloys across restart and delivers both to the Barrel once unblocked. The [stock Java case](../tests/client/create-basin-native-receivers.txt) retrieves the visible alloy from the Barrel.
- [x] A Basin can feed a lower Chute with released upward fan flow and an eligible input-chute route.
  The [cold Survival case](../tests/scenarios/create-basin-fan-chute.txt) proves the diagonal lift, reversal, normal restart, and refusal until an eligible route connects. The [stock Java case](../tests/client/create-basin-fan-chute.txt) recovers one paid alloy from above the fan.
- [x] A fan-driven Chute draws loose items from below its opening over the released suction distance.
  The [Survival case](../tests/scenarios/create-chute-fan-suction.txt) keeps a marked stack just outside 64 RPM range, collects and transfers it at 128 RPM, then refuses a second stack until a solid obstruction is removed.
- [x] A Chute displays the released streams for upward and downward airflow.
  The [Java case](../tests/client/create-chute-fan-airflow.txt) collects real dropped stock and checks the original sprites under a suction opening, through a Window and at an open outlet. Reversing the fan stops suction particles and displays the downward stream.
- [x] A rising Chute collects a centered Belt or Depot item across the released gap below its opening.
  The [cold survival case](../tests/scenarios/create-chute-centered-input.txt) retains paid Depot shards and Belt flint outside the weaker pull, refuses the blocked Depot, then carries both marked batches through a restart and into separate Barrels. The [stock Java case](../tests/client/create-chute-centered-input.txt) supplies both handlers by hand and verifies the exact counts after delivery.
- [x] A Basin sends eligible paid items into a lower Millstone regardless of its current speed. The Millstone processes the waiting stock when powered.
  The [cold Survival case](../tests/scenarios/create-basin-native-millstone.txt) pays for the andesite before the stopped Millstone takes it, preserves the loaded input and mills exactly one cobblestone after power returns. The [stock Java case](../tests/client/create-basin-native-receivers.txt) collects it empty-handed.
- [x] A Basin feeds a paid result into a lower upward Mechanical Saw even while the Saw is stopped.
  The [cold Survival case](../tests/scenarios/create-basin-processor-delivery.txt) pays one alloy, saves it in the stopped Saw, and recovers the default recipe's four Andesite Bars after power returns. The [stock Java case](../tests/client/create-basin-processor-delivery.txt) collects all four from the Depot.
- [x] A Basin feeds a lower Item Drain through its horizontal intake. An occupied Drain takes no further stack, and a drainable batch supplies one container at a time.
  The [cold Survival case](../tests/scenarios/create-basin-processor-delivery.txt) keeps a spent bottle behind a solid block and the remaining paid bottles upstream. It verifies 500 mB and both spent containers without losing the two remaining bottles. The [stock Java case](../tests/client/create-basin-processor-delivery.txt) checks the same blocked and resumed line.
- [x] A Basin feeds a lower Weighted Ejector only when it has charged. Redstone still holds the admitted stack until the Ejector can launch.
  The [cold Survival case](../tests/scenarios/create-basin-processor-delivery.txt) leaves two paid dyes upstream while uncharged, keeps the admitted stack through a restart, and pays both dyes once to the Depot after the redstone is removed. The [stock Java case](../tests/client/create-basin-processor-delivery.txt) sees the final Depot display.
- [x] A Basin keeps fluid outputs in its separate outlet queue when a lower Item Drain exposes a tank but refuses external filling.
  The [cold Survival case](../tests/scenarios/create-basin-directional-capabilities.txt) preserves two complete Honey doses across restart with the Drain empty. A replacement Basin takes one at a time as the player frees space by filling a bucket. The [stock Java case](../tests/client/create-basin-directional-capabilities.txt) recovers a queued dose with a bucket.
- [x] A Basin selects a lower Crushing Wheel Controller only when it faces down or along the outlet direction.
  The [Survival case](../tests/scenarios/create-basin-directional-capabilities.txt) keeps a paid Raw Iron Block out of a reversed Crusher and verifies both valid directions. The [stock Java case](../tests/client/create-basin-directional-capabilities.txt) shows the refused item staying visible, then collects the released Crushed Raw Iron.
- [x] A Basin recipe filter chooses the primary item result, or the first fluid when the recipe produces only fluids. A recipe that does not match leaves its inputs untouched.
  The [cold item case](../tests/scenarios/create-basin-recipe-filter.txt) preserves owned filters and refuses a Press's secondary byproduct. The [fluid list case](../tests/scenarios/create-basin-fluid-recipe-filter.txt) installs and later returns an owned List Filter while producing one 125 mB bioethanol batch. The [brewing case](../tests/scenarios/create-basin-brewing-result-filter.txt) keeps the inputs until a plate matches the brewed potion rather than its water. The [stock Java case](../tests/client/create-basin-recipe-filter.txt) installs and recovers a marked List Filter and drives both item and fluid output plates in Survival.
- [x] Contraptions
- [x] A Redstone Contact moved by a piston, gantry, or rope pulley powers a fixed opposing contact and releases it when the contraption moves away.
  Native [piston](../tests/scenarios/create-piston-moving-contacts.txt), [gantry](../tests/scenarios/create-gantry-moving-contacts.txt) and [rope pulley](../tests/scenarios/create-rope-pulley-moving-contacts.txt) cases reject a same-facing receiver. The piston retains its active receiver after a cold restart, then releases it and leaves a valid stationary pair working.
- [x] A Redstone Contact on a mechanical bearing or windmill uses its rotated facing, powering only the opposing receiver.
  The [cold bearing](../tests/scenarios/create-bearing-moving-contacts.txt) and [windmill](../tests/scenarios/create-windmill-moving-contacts.txt) cases drive real lamps. The [stock Java case](../tests/client/create-moving-contact-actuator-family.txt) shows the correctly facing lamp light and go dark while the wrong-facing lamp stays off.
- [x] Both Clockwork hands use their own moving Redstone Contact receiver; moving one hand away does not release the other's signal.
  The [cold Clockwork case](../tests/scenarios/create-clockwork-dual-moving-contacts.txt) lights both lamps across restart before moving only the minute hand. The [stock Java case](../tests/client/create-moving-contact-actuator-family.txt) sees both lamps, then only the hour lamp, and finally neither after stopping.
- [ ] Train- and minecart-mounted Redstone Contacts activate opposing fixed receivers as their carriages pass.
  On an ordinary [mounted cart](../tests/scenarios/create-cart-assembler-moving-contacts.txt), a north-facing Contact turns east, activates a west-facing receiver and keeps another powered while parked across restart. The first receiver dispenses one marked shard; the wrong-facing control stays dark. After the cart lands, the ordinary opposing blocks still power each other until one is removed. The [Survival client](../tests/client/create-cart-assembler-moving-contacts.txt) uses the paid board and checks the delivered stacks for the normal and paused carts. Coupled carriers, derailment and other actor families are not established here.
- [x] Moving Redstone Contacts on standard train carriages activate correctly facing trackside receivers on straight track, then release them when the carriage has passed.
  The [native cold case](../tests/scenarios/create-train-mounted-world-actors.txt) triggers a dropper to deliver one marked copper ingot, leaves the wrong-facing dropper full, and retains that result after restart. The [stock Java Survival case](../tests/client/create-train-mounted-world-actors.txt) opens the actual chest and sees the delivery. Curve/grade geometry and coupling or derailment on a live receiver remain open.
- [x] A Desk Bell attached to a standard train carriage rings when the assembled train starts moving.
  Both cases above hear the released Desk Bell sound after the paid departure, not while setting up the parked carriage. Minecart-mounted bells and wider reversal and disassembly behavior remain open.
- [x] Boilers and steam engines
- [x] Packages, chain conveyors and mail
- [x] Displays and redstone controls
- [x] Interrupted saves keep inputs and outputs
- [ ] Trains, tracks, stations and schedules
  - [Multi-stop schedules](../tests/scenarios/create-train-multiple-stops.txt) check each leg before installation. Select the first station, use **Travel to Station** in the held schedule editor, then select the next station. Each stop uses the same wait settings. Restart preserves the next destination. A route cycles when there is a return path. Per-stop settings and station name filters remain open.
  - [Schedule instructions](../tests/scenarios/create-train-instructions.txt) set the display title and limit train speed to 5?100% in steps of five. Set them after selecting a destination. They run after the previous stop's waits and persist through restart. A blank title restores the station name.
  - [Item](../tests/scenarios/create-train-cargo-storage.txt) and [fluid](../tests/scenarios/create-train-cargo-fluids.txt) waits use mounted inventories and tanks. Compare counts with `>10`, `=3 stacks minecraft:copper_ingot` or `=1 minecraft:water_bucket`. Only full stacks count in stack mode. Fluid comparisons use millibuckets. The editor accepts simple item IDs. Configured filter stacks remain open.
  - [Chunk Unloaded](../tests/scenarios/railways-chunk-waits.txt) checks entity simulation at the station controller. A visible station can be outside simulation distance.
  - [Station Powered](../tests/scenarios/create-train-station-waits.txt) waits for power at the actual station, survives restart and returns an editable schedule. [Scheduled Delay](../tests/scenarios/create-train-wait-delay.txt) accepts 0 to 120 ticks, seconds or minutes (`5s`, `20t`, `2min`). [Time of Day](../tests/scenarios/create-train-wait-clock.txt) accepts a clock and optional repeat interval (`08:00 2h`).
  - [Cargo Inactivity](../tests/scenarios/create-train-cargo-idle.txt) waits past the configured delay since the last item, fluid or mail exchange on any carriage.
  - [Players Seated](../tests/scenarios/create-train-players.txt) counts real player passengers at any seat in the train. Use `=2` for exactly two or `>=2` for at least two, up to 20. Right-click a carriage seat to board. Leashed mob boarding remains open.
  - [Redstone Link](../tests/scenarios/create-train-link-pair.txt) hears matching transmitters across loaded dimensions. Enter `powered minecraft:iron_ingot minecraft:gold_ingot` or [`unpowered`](../tests/scenarios/create-train-link-off.txt) for the empty pair. Omit a trailing slot or use `-` for an empty slot. Append `#RRGGBB` to match a dyed item.
  - [The release factories](../mods/create/factory-rules.json) bind all nine built-in wait types. In **Wait groups**, `powered & redstone_link powered | delay 2min` waits for station power, then a wireless signal, with a two-minute alternative. [Completed steps survive restart](../tests/scenarios/create-train-wait-groups.txt).
- [x] Multiple name-filter destinations in one train schedule. The release gives each destination instruction its own name filter and wait group; the current name editor sets one named destination.
  [One-shot](../tests/scenarios/create-train-multiple-named-destinations.txt) and [repeating](../tests/scenarios/create-train-named-itinerary-cycle.txt) named itineraries now preserve distinct waits and authored order through a restart. The [Java editor check](../tests/client/create-train-multiple-named-destinations.txt) adds, edits and removes a second filter and reopens the carried itinerary after reconnect.
- [x] Player-selectable cyclic train schedules. The release schedule editor explicitly toggles and saves whether the itinerary repeats; the port currently infers cycling from a return path.
  Newly editor-authored schedules default to repeat; existing serialized plans keep their existing mode. [Physical single-stop](../tests/scenarios/create-train-single-repeat.txt) and [named single-stop](../tests/scenarios/create-train-single-named-default-repeat.txt) routes repeat the wait at that stop without returning to the installation station.
- [x] Reclaimed train schedule progress. The release carries the active itinerary entry on the returned item, resumes it when reinstalled, and lets the player reset to the first entry in the editor.
- [ ] Score traffic from other scheduled trains according to their distance to arrival and the time they have waited at a signal.
  Native and stock Java Survival runs cover a short fork blocked by a second scheduled train, the successful paid wildcard service on the longer fork, and correct release after restart. Exact subsecond wait persistence and the full approach/arrival/hold timing matrix remain open.
  The [two-train routing case](../tests/scenarios/create-train-parked-route-cost.txt) covers a paid named schedule selecting a farther clear branch instead of the shorter route past a parked train. This does not replace signal reservations.
- [ ] Depot-backed automatic train schedules. The release reads a reusable schedule from the adjacent Depot on arrival or placement and supports taking the Depot item back through the station.
  The port's [hopper-fed station slot](../tests/scenarios/create-train-station-auto-schedule.txt) starts an idle docked train without consuming the original; ordinary restart, player pickup and station break preserve the marked item. The [stock Java case](../tests/client/create-train-station-auto-schedule.txt) uses the Hopper menu and retrieves the exact original after reconnect. Adjacent Depot interaction and already scheduled arrival behavior remain open.
- [x] Station comparators report actual train presence. In the release, a docked train gives 15 and an empty or merely selected station gives 0.
  The [native scenario](../tests/scenarios/create-train-ground-station-automation.txt) and [stock Java case](../tests/client/create-train-ground-station-automation.txt) show zero at both empty linked stations, 15 only at the docked train, and the outputs reversing after a paid dispatch and staying correct after reconnect.
- [ ] Ground-loaded automatic station schedules. A schedule can land on the station and enter its built-in Depot behaviour without turning the station into a separate Depot block.
  The Depot behaviour mentioned above belongs to the Train Station block entity itself; an adjacent Depot is not required.
  Those cases also reject a dropped cobblestone, take a player-dropped authored schedule, dispatch the train, and return the original marked schedule exactly once after restart. Storing blank schedules and replacing an existing itinerary on arrival remain open.
- [x] A Train Station's internal Depot stores a blank schedule dropped onto it or inserted by a Hopper, without assigning a route, and returns the original item.
  The [cold native case](../tests/scenarios/create-train-station-blank-depot.txt) keeps and returns the same marked blank through both inputs without moving the docked train. The [stock Java Survival case](../tests/client/create-train-station-depot-lifecycle.txt) retrieves that unchanged blank.
- [x] An arriving train can adopt the Train Station's authored automatic schedule even when the train already has a normal itinerary.
  The [cold native case](../tests/scenarios/create-train-station-depot-arrival.txt) replaces an arriving train's redstone wait with the Depot's authored clock wait, dispatches after restart, and returns exactly the original Depot item. The [stock Java Survival case](../tests/client/create-train-station-depot-lifecycle.txt) routes an already scheduled train to the farther station and retrieves both marked originals. Active manual takeover and custom operator mail are not covered.
- [x] A Train Station's automatic schedule honors the authored itinerary's saved progress when installing its copy.
  The [native Survival ticket](../tests/scenarios/create-train-station-depot-progress.txt) reclaims a paid itinerary at stop two, resumes its redstone wait even when stop one is unreachable, keeps waiting across a restart, and returns the same saved entry when picked up. The [stock Java case](../tests/client/create-train-station-depot-progress.txt) delivers the train to the second named destination and returns the original item with its exact saved itinerary and custom marker.
- [x] Installing a Train Station's automatic schedule awards the released Conductor advancement and plays the released confirmation sound and particles.
  The [stock Java case](../tests/client/create-train-station-depot-progress.txt) shows no award or particles when the ticket lands at an empty station. On arrival and installation, the station awards its placer Conductor and sends the confirmation ding, happy villager particles and end rods. Stations placed by earlier builds have no recorded placer to award retroactively.
- [ ] Right-clicking a stocked Train Station with an ordinary held item returns its Depot schedule and plays the released item pickup sound; holding a Wrench or Filled Map takes its own interaction instead.
- [ ] Using a Filled Map on a linked Train Station toggles the station's marker on that map.
- [ ] Train cross-signal route reservations. The release reserves the signal sections along the chosen path through a junction, releasing the claims as the train advances or cancels navigation.
  A [scheduled train checks its selected exit](../tests/scenarios/create-train-cross-signal-selected-exit.txt) and reserves the sections leading to it, leaving the alternate exit's own signal green. The [Java case](../tests/client/create-train-cross-signal-selected-exit.txt) checks the visible reserved lamp, an ordinary restart, and arrival. Two [competing paid trains](../tests/scenarios/create-train-crossing-advance-claims.txt) and the [stock Java rerun](../tests/client/create-train-crossing-advance-claims.txt) cover the distinction between an unentered claim and wheel occupancy: the other route is held until redstone forces the first train's selected exit red, then its lamp releases across a cold reconnect. A manual takeover while a live competitor is held by an unentered claim remains open.

- [x] An automatic Train Schedule refuses to enter a signal boundary from a side with no linked signal box, and can use it once that side gets a box.
  In the [stock Java service](../tests/client/create-train-forced-signal-fork.txt) the second train stays docked with its paid Fork Near ticket when only a back-facing box is present, whether powered or unpowered. Installing an unpowered facing box lets the same ticket finish at Fork Near without moving the first train from Fork Far. The [single-sided native fork](../tests/scenarios/create-train-one-way-signal-fork.txt) also chooses a lawful alternate instead of entering from the back.
- [x] Train path search gives a redstone-forced signal a finite directional cost, letting a cheaper unpowered route win without treating the signaled edge as impassable.
  The [powered fork](../tests/scenarios/create-train-forced-signal-fork.txt) and [two-box opposite-power control](../tests/scenarios/create-train-forced-signal-reverse.txt) compare the same paid wildcard schedule and physically empty tracks. The [sole selected exit](../tests/scenarios/create-train-cross-signal-selected-exit.txt) still holds the train until the signal clears, even across a restart. In [stock Java](../tests/client/create-train-forced-signal-fork.txt), the player hands over one wildcard ticket and sees the train at Fork Far after reconnecting while the shortcut remains powered red.
- [x] When a scheduled train compares routes through occupied signal groups, the first occupied boundary adds the release's waiting-dependent penalty and successive occupied boundaries on that path add progressively less.
  In Create 6.0.10's navigation search the remaining penalty is shared by the explored frontier; another fork can consume part of it before the chosen route is reached.
  The [paid native fork](../tests/scenarios/create-train-occupied-signal-fork.txt) picks a farther clear station from an independent perpendicular carriage's actual wheels; after restart the chosen train stays docked and the short exit stays red without power. The shared Rust frontier covers halved successive charges, exhausted siblings and forced-before-occupied precedence.
- [x] A scheduled train waiting at a cross signal rechecks its current instruction after 50 stopped ticks and then every 100 ticks while unreserved; a wait at an ordinary entry signal does not trigger that timed recheck.
  With the [same paid wildcard and longer detour](../tests/scenarios/create-train-cross-signal-wait-replan.txt), the train holds before the yellow cross and then takes the clear Long branch without moving the blocker. The [ordinary-entry control](../tests/scenarios/create-train-entry-signal-keeps-instruction.txt) waits 180 ticks before the junction, then finishes at its original Near stop after the player clears both obstructions. In [stock Java Survival](../tests/client/create-train-occupied-signal-fork.txt) the player authors and pays the ticket, sees the held carriage, and sees the train dock at the clear alternate after reconnecting while the original perpendicular train still occupies the short exit.
- [x] At a flat straight rail crossing, a train occupying a perpendicular signal section holds the other train at its unpowered red entry until the last wheel clears, without joining the two routes.
  The [two-train native route](../tests/scenarios/create-train-diamond-signal-exclusion.txt) and [stock Survival route](../tests/client/create-train-diamond-signal-exclusion.txt) follow the held train through a cold restart, move the blocking carriage past its exit, then finish both paid timetables on their original rail graphs.
- [ ] Intersecting Create signal sections also share occupancy where the released half-block curve segments cross straight track or another curve.
  The [native case](../tests/scenarios/create-train-curved-crossing-conflict.txt) and [stock Survival case](../tests/client/create-train-curved-crossing-conflict.txt) follow a real straight-route train held before and after reconnect by the independent curve route, then release after the last wheel clears. Both shapes have geometry tests; two curved routes still need an in-game witness.
- [x] Pause and resume a train schedule with manual takeover. The release pauses the schedule when a player takes the controls and resumes the retained itinerary when the player next uses the seated conductor.
  The [Survival lead gesture](../tests/client/create-train-leashed-conductor.txt) also boards the player's own leashed mob at a stationary seat before assembly. The original conductor survives a restart and completes the paid trip.
  The [mounted-seat check](../tests/client/create-train-mounted-leashed-conductor.txt) boards an actual player-led mob onto an already assembled carriage and verifies its seat after reconnect.
- [x] Configurable train construction reach and bogey limit. The release sets the maximum track connection reach, station assembly reach, and bogey count independently.
  Create's `server.toml` reads `maxTrackPlacementLength` (16–128, default 32), `maxAssemblyLength` (5–512, default 128), and `maxBogeyCount` (1–200, default 20) under `[trains]`. The [native case](../tests/scenarios/create-train-construction-limits.txt) covers straight and curved placement and a two-carriage restart. The [stock Java case](../tests/client/create-train-construction-limits.txt) connects at the limit, pays for two bogeys, and keeps the rejected sites and the final casing unchanged after reconnecting.
- [ ] Configurable powered and unpowered train speed, turning speed, and acceleration. Released server settings affect hand-driven and scheduled train movement.
  The [native](../tests/scenarios/create-train-configured-motion.txt) and [stock Java](../tests/client/create-train-configured-motion.txt) cases cover an unpowered zero-speed cab and a paid, fueled straight-line schedule. The original schedule, empty bucket and five iron ingots can be recovered after reconnecting. The full curved-speed and acceleration profiles remain unverified in play.
- [x] Honor the released manual train speed modifier when driving a train. The configured straight-speed multiplier also caps manual turn speed, independently of automatic schedules.
  The [native](../tests/scenarios/create-train-manual-stop.txt) and [stock Java](../tests/client/create-train-manual-stop.txt) cases prove a mounted driver cannot move at zero while the same unfueled train completes its authored route and returns the destination after restart. The [stock turn case](../tests/client/create-train-manual-curve.txt) uses a 0.125 modifier and follows its timed straight and curved boundaries with an actual mounted player. Reverse and carried-throttle cap ordering have focused unit coverage; the broader acceleration and powered/turn profile above remains partially verified.
- [x] Honor the release's configurable hostile-mob seating rule.
  The released `[logistics]` setting `seatHostileMobs` defaults to true. The [default case](../tests/scenarios/create-seat-mob-policy-default.txt) seats a pig, zombie and slime. The [disabled case](../tests/scenarios/create-seat-mob-policy-disabled.txt) keeps both hostile mobs off without stopping the pig or a player. The [stock Java case](../tests/client/create-seat-boarding-and-landing.txt) observes this split and pays for, places and uses a seat.
- [x] Create Seats halve a falling mob's distance before the vanilla fall-damage threshold.
  The [native case](../tests/scenarios/create-seat-landing.txt) and [stock Java case](../tests/client/create-seat-boarding-and-landing.txt) drop pigs from the same height above a Seat and an ordinary slab. The Seat pig lands at full health and mounts; the slab pig loses health.
- [ ] Standard Seats use the released rebound for living and nonliving entities that do not board, unless bounce is suppressed.
  The native case observes a dropped item rebound instead of stopping. Real-client player rebound and the crouch-suppressed edge remain unverified.
- [ ] Tamable mobs seated by Create take the native sitting pose without changing their owner's command.
- [ ] Placed Create Seats use the release's different collision shapes for players and other entities.
- [ ] Mob pathfinding classifies a placed Create Seat as a rail.
- [ ] Simulated fake players pass through the stationary Create Seat interaction without claiming a seat.
- [ ] Ordinary trains derail on contact and can be recovered by relocating a wreck with a wrench. The release retains both trains and does not automatically clear the wrecks after a restart.
  The [native](../tests/scenarios/create-ordinary-train-collision.txt) and [stock Java](../tests/client/create-ordinary-train-collision.txt) cases collide a moving and a parked standard train on the same straight track, then recover only one wreck and confirm both positions stay distinct after reconnecting. Collisions on curves and recovery of a scheduled train's cargo remain open.
- [x] Moving trains damage colliding grounded mobs and players independently of train-to-train derailment. The release exposes a `trainsCauseDamage` server setting for these impacts.
  The [manual](../tests/scenarios/create-train-grounded-impact.txt) and [scheduled](../tests/scenarios/create-train-scheduled-impact.txt) trips each hit only the ordinary grounded golem, leaving airborne and off-track controls unharmed. The [disabled switch](../tests/scenarios/create-train-grounded-impact-disabled.txt) preserves all three. The [stock Java case](../tests/client/create-train-grounded-impact.txt) proves actual contact, audible feedback, knockback, and driver safety. Angled contacts and unseated riders standing on a carriage remain open verification cases.
- [ ] Award the released train run-over advancement when the player controls the carriage during a fatal impact.
- [ ] Palettes and doors
  - Server checks cover [station direction and manual toggles](../tests/scenarios/create-train-door-controls.txt), [floor settings](../tests/scenarios/create-elevator-door-controls.txt) and [paired sliding doors](../tests/scenarios/create-moving-sliding-doors.txt) through assembly and restart.
- [ ] Client parity: models, ponder, sounds
- [x] Standard small and large bogeys draw their distinct running gear and roll as a mounted carriage travels on straight track.
  The [native two-bogey case](../tests/scenarios/ws3-train-assembly.txt) keeps both sizes through restart and removes the mounted wheels when the train is disassembled. The [stock Java case](../tests/client/create-standard-bogey-running-gear.txt) pays for both bogeys, sees the exact wheel meshes and large drive linkage on the rails, then drives past the station. The small axle changes its phase and the large wheel visibly interpolates between client ticks.
- [ ] Each standard bogey pivots and pitches independently as its own wheel points follow curves and grades.
- [ ] The large standard bogey drive belt scrolls with the wheels.
- [x] A Cart Assembler installs onto a supported straight rail, retaining the rail's type and axis and copying a Controller Rail's direction. Slopes and bare blocks refuse the item without charging it.
  The [cold native case](../tests/scenarios/create-cart-assembler-installation.txt) installs a paid Detector Rail shell, rejects stone and an ascending rail, and retains a restored Controller Rail's orientation after restart.
- [x] A stationary Cart Assembler can exchange its rail, change orientation with a Wrench, follow neighboring redstone, and return its shell while leaving the installed rail in place on sneak-wrench.
  The [cold native case](../tests/scenarios/create-cart-assembler-rail.txt) verifies exact payments, same-type refusal, redstone across restart, and the retained Activator Rail. The [stock Java case](../tests/client/create-cart-assembler-rail-lifecycle.txt) pays for the installation and replacement, sees the powered rail model, and reclaims the shell without collecting the restored Powered Rail.
- [x] Mining a stationary Cart Assembler or removing its supporting block to leave an empty cell pays its shell and installed rail only once.
  The [native mining case](../tests/scenarios/create-cart-assembler-installation.txt) and [cold support-loss case](../tests/scenarios/create-cart-assembler-support.txt) distinguish the correct installed rail from an unaffected neighbor. The stock case breaks the actual support with a pickaxe and sees both exact drops.
- [x] A Cart Assembler tests the release's rigid support shape rather than requiring a full block or relying only on an empty cell.
  The [cold native](../tests/scenarios/create-cart-assembler-rigid-support.txt) and [stock Survival](../tests/client/create-cart-assembler-rigid-support.txt) cases keep paid shells over a hollow cauldron rim and a top slab. A bottom slab or iron bars leave an incomplete rim and release one shell plus its installed rail.
- [ ] The Cart Assembler's player collision leaves a rail channel; minecarts pass through without colliding, and other entities collide with the full block.
  The [native contact case](../tests/scenarios/create-cart-assembler-mover-geometry.txt) proves a native minecart can coast through the casing while a loose ingot still collides. Stock Survival confirms the visible coast and permits a real Wrench use with the released outline. Player-side collision prediction and native rail steering are not verified by these tests.
- [ ] A minecart crossing a powered Cart Assembler mounts a real contraption; the release's movement setting and demounting behavior govern the ride.
  On regular rails, the [native ride](../tests/scenarios/create-cart-assembler-mounted-lifecycle.txt) carries a slime-mounted Barrel through restart, skips a blocked exit, and returns the original marked contents at the next clear exit. An [open Barrel](../tests/scenarios/create-cart-assembler-open-barrel.txt) stays with its viewer; closing it lets the same cart take it. A [Survival hit](../tests/scenarios/create-cart-assembler-damage-recovery.txt) cannot strand the load. Movement settings, other carrier types, and larger or more complex structures remain unverified.
  The [stock Survival ride](../tests/client/create-cart-assembler-mounted-lifecycle.txt) reopens the demounted Barrel, and the [stock damage case](../tests/client/create-cart-assembler-damage-recovery.txt) retrieves its original marked stack after restart. [Creative hits](../tests/scenarios/create-cart-assembler-creative-damage.txt) leave an obstructed marked cart intact, then restore its load exactly once when clear, while the empty control disappears without a cart drop.
  On [identical bends](../tests/scenarios/create-cart-assembler-cargo-turning.txt), ordinary cargo rotates with the cart or stays locked as set on the assembler. After restarting, the [Survival client](../tests/client/create-cart-assembler-cargo-turning.txt) breaks the two carts and opens the east-facing Barrel with its three marked copper ingots and the north-facing Barrel with its two marked gold ingots. Pausing working actors is not established by these freight cases. The separate [moving-actor ride](../tests/scenarios/create-cart-assembler-moving-contacts.txt) compares real dropper deliveries: both modes trigger the straight receiver, but only Always face toward motion triggers the receiver inside the bend.
- [ ] Wrenching an eligible mounted cart picks up the contraption and carrier as one placeable item. Survival respects `survivalContraptionPickup` and blocks marked no-pickup; placing the item on a valid rail restores its carried structure.
- [ ] A Furnace Minecart mounted in a contraption burns eligible fuel from its carried storage to keep moving.
- [ ] A structure over two aligned Cart Assemblers can couple two minecarts beneath it. Both carts must reach assemblers set to disassemble before the structure comes off.
- [x] On an ordinary minecart, the installed Powered, Controller, Activator or Detector Rail selects the release's assembly, disassembly, kick, braking or pass-through action from redstone and occupancy.
  The [native traffic case](../tests/scenarios/create-cart-assembler-installed-rail-actions.txt) carries two marked Barrels. An unpowered Activator passes the first to a powered Activator; a Detector unloads the second, leaves it in place while a player occupies the next cart, then loads it when the player gets out. Oppositely oriented Controllers launch stopped carts in their fitted directions. The [stock Survival trip](../tests/client/create-cart-assembler-installed-rail-actions.txt) pays for its cart and shells and opens the returned Barrel. A fitted Controller sends an approaching cart back at 0.4 blocks/tick dry and 0.2 submerged. On a Detector, two conducting neighbors send the cart east; east alone sends it west, and clear sides preserve its incoming direction.
- [ ] A Schematicannon needs both the Cart Assembler shell and its installed rail when placing an assembler from a schematic.
- [x] Pistons cannot move a placed Cart Assembler.
- [x] [Mechanical Saw server setting](../tests/scenarios/create-saw-recipe-controls.txt) `recipes.allowStonecuttingOnSaw` disables vanilla stonecutting without disabling Create cutting recipes.
- [x] [Mechanical Press `recipes.bulkPressing`](../tests/scenarios/create-bulk-machines.txt) processes an admitted stack in one stroke on the ground, belts and Depots; the default remains one item.
- [x] [Upward Mechanical Saw `recipes.bulkCutting`](../tests/scenarios/create-bulk-machines.txt) admits an ordinary stack instead of one item, preserving the input stack limit and cutting results.
- [ ] Mechanical Mixer can automate eligible ordinary shapeless recipes without stealing square compression recipes from the Mechanical Press.
- [x] A moving Mechanical Drill takes a contiguous column of sand, red sand or concrete powder from the top and retries its real break target after the released settling pause.
  The [three-boot native case](../tests/scenarios/create-mounted-drill-gravity-custody.txt) preserves a separate sandstone cap, saves the first drop and the active pause while the drill is mounted, then resumes with all four harvest items in the same marked chest and no spill. The [stock Java case](../tests/client/create-mounted-drill-gravity.txt) hears the material sound, observes and clears cracks at the actual aim, then opens the restored chest in Survival after reconnecting.
- [x] Mounted Mechanical Drills use the same top-first column rule for registered add-on blocks that inherit the released FallingBlock behavior.
  The [native Alex's Caves case](../tests/scenarios/create-mounted-registered-gravity.txt) harvests Metal Swarf, Guano Block and Unrefined Waste from their supported column, while a separate Guano Layer is not selected. The [stock Survival case](../tests/client/create-mounted-saw-plough-gravity.txt) recovers the Swarf from carried storage.
- [x] A moving Mechanical Saw applies the released falling-column target selection before its own tree-cutting callback.
  The [native case](../tests/scenarios/create-mounted-saw-plough-gravity.txt) selects red sand above the log without taking the log or using the Drill's pause. The [stock Survival case](../tests/client/create-mounted-saw-plough-gravity.txt) collects that one red sand.
- [x] A moving Snow Plough applies the released falling-column target selection and settling pause after admitting its plough-specific target.
  The [native cold case](../tests/scenarios/create-mounted-saw-plough-gravity.txt) keeps a rail in place while its sand settles, then clears the rail and leaves mature wheat untouched. The [stock Survival case](../tests/client/create-mounted-saw-plough-gravity.txt) receives one sand and one rail from the chest.
- [x] Mechanical Mixer brews stock vanilla potions in 1,000 mB batches with one reagent, controlled by the released default-on allowBrewingInMixer setting.
  - The [Awkward Potion case](../tests/scenarios/create-mixer-stock-brewing.txt) verifies one reagent, no debit on 750 mB, cold persistence and bottle withdrawal. The [disabled case](../tests/scenarios/create-mixer-brewing-disabled.txt) keeps water and wart before and after restart. The [stock Java scene](../tests/client/create-mixer-stock-brewing.txt) observes the Basin potion sprite and bottles the result. Registered mod/dynamic brewing and decorated potion inputs are not part of this proof.
  - The [disabled stock Java case](../tests/client/create-mixer-brewing-disabled.txt) keeps real Survival water and wart visible in the Basin. The native enabled case also routes a later 1,000 mB brew to a lower Basin without a duplicate result.
- [x] Mechanical Mixer handles eligible registered add-on brewing recipes in supported potion containers.
  The [native case](../tests/scenarios/create-mixer-registered-brewing.txt) brews placed Alex's Caves Magnetizing from paid ingredients, keeps the wrong reagent, preserves the named fluid through restart, and extends it in a lower Basin before bottling. The [Java case](../tests/client/create-mixer-registered-brewing.txt) bottles and drinks the brewed potion and receives the original effect. Dynamic recipes aren't exposed by the registered-only lookup.
- [x] Mechanical Mixer requires Basin heat before starting and when paying a potion recipe. Cooling during a stroke keeps the fluid and reagent.
  The [stock Java case](../tests/client/create-mixer-stock-brewing.txt) cools an already admitted stroke before payment, then reheats and finishes without replacing any inputs.
- [ ] Basin under the Mechanical Press can automate ordinary recipes with four or nine matching ingredients.
  - [Pack recipe automation](../tests/scenarios/create-crafting-machine-pack-recipes.txt) uses shipped Create, Create Crafts & Additions, and Create: New Age recipes. The [vanilla recipe automation scenario](../tests/scenarios/create-crafting-machine-routes.txt) also covers source-identified vanilla orange dye in the Mixer, iron and honey blocks in the Press, and the four glass-bottle remainders after a cold restart. [Refusal coverage](../tests/scenarios/create-crafting-machine-vanilla-refusal.txt) checks a same-ID datapack replacement and a manual-only recipe without consuming inputs.
- [x] An in-flight Mechanical Mixer or Press cycle completes its admitted processing recipe when a datapack replaces that recipe. The next cycle uses the new recipes.
  The [Survival case](../tests/scenarios/create-basin-active-reload.txt) checks both outputs, the next Mixer recipe, and the Press refusing a recipe moved to the Mixer. The [Java client case](../tests/client/create-basin-active-reload.txt) collects the two admitted outputs.
- [x] Mechanical Crafter `recipes.allowRegularCraftingInCrafter` can disable ordinary crafting while retaining Mechanical Crafting recipes.
- [x] Mechanical Crafter returns the original patterned banner when copying it, without losing the pattern or the original's custom data.
  The [Survival case](../tests/scenarios/create-crafter-banner-original.txt) keeps both patterned banners after a restart. The [Java client case](../tests/client/create-crafter-banner-original.txt) opens the output barrel and checks both banners together.
- [x] Mechanical Crafter `recipes.maxFireworkIngredientsInCrafter` limits the number of occupied slots in a rocket recipe. An over-limit craft returns its inputs.
  The [default](../tests/scenarios/create-crafter-firework-default.txt) produces exactly three rockets with the supplied star, and the [lowered limit](../tests/client/create-crafter-firework-limit.txt) returns all three marked ingredients to the player without a rocket.

- [x] [Splash potion fluid round-trip](../tests/scenarios/create-potion-fluid-roundtrip.txt): an Item Drain takes one bottle for 250 mB, a tank preserves its contents and bottle type through a restart, and a Spout fills one bottle with the same potion. Incompatible bottle kinds do not merge.

- [x] The Spout turns cinder flour into glowstone dust, gunpowder, or redstone with 25 mB of regular Night Vision, Harming, or Strength potion, respectively; splash and lingering fluid do not match those recipes.
  The [Survival processing case](../tests/scenarios/create-spout-potion-materials.txt) drains and pumps the potions without injecting fluid and pays the three outputs. The [Java client case](../tests/client/create-spout-potion-materials.txt) checks loading and collecting each output from a Depot.

- [x] A powered open pipe can use Builder's Tea to give a nearby player brief Haste I without particles or a status icon. Leaving the outlet's area lets Haste expire.
  The [Survival case](../tests/scenarios/create-builder-tea-shower.txt) feeds a bottle to an Item Drain, and the [Java client case](../tests/client/create-builder-tea-shower.txt) checks the outlet and that the effect does not follow the player.

- [x] The Hose Pulley can place and reclaim finite registered liquid sources, not just water and lava. It uses one bucket per source block.
  [Survival](../tests/scenarios/create-hose-registered-fluids.txt) transfers Honey, Bioethanol and Ink in both directions, with a restart before reclaiming Bioethanol. The [Java client](../tests/client/create-hose-registered-fluids.txt) checks all three placed source models; the Ink texture uses the port's fallback.

- [x] An ordinary open pipe places a finite registered liquid source after buffering one bucket, and can pump that source back into a tank.
  The [Survival case](../tests/scenarios/create-open-pipe-registered-fluids.txt) and [Java client case](../tests/client/create-open-pipe-registered-fluids.txt) feed and reclaim honey, bioethanol, and ink.
- [x] Encased Fluid Pipe art switches between the released flat or open face on each side when the exact local Create release art is supplied.
  The [local-source Java case](../tests/client/release-multipart-machines.txt) checks both signed cardinal faces; the [no-source case](../tests/client/release-multipart-fallbacks.txt) sees the copper fallback. The native drain still rotates with its bearing after a restart.

## Create More Recipes
- [x] Snow golem capture with the empty cooler
- [x] Snowman cooler, block spout and smithing press
- [x] Fan processing with solid blocks, water and registered fluids
- [x] All 9 recipe definitions checked against 1.2.1-fix1
- [x] Bearing assembly, rotation and restart for the cooler, spout and press
- [x] Moving cooler head and conductor hat, viewer facing and scrolling flame (#2688)

## Create: New Age
- [x] Energiser, motors and generators (36 blocks, 18 items, 55 recipes)
- [x] Open and play [all eight Ponder families](../tests/client/ponder-create-new-age-all.txt) and check the energiser beam, filter slot, reactor flaps, scene effects and stressometers
- [x] [Street-light charge and restart](../tests/scenarios/create-new-age-street-light.txt), [stationary routing](../tests/scenarios/create-new-age-composite-energy.txt), [foreign extraction](../tests/scenarios/create-new-age-foreign-pull.txt) and [mounted power](../tests/scenarios/create-new-age-mounted-energy.txt)
- [x] Forced-crash conservation across [stationary owners](../tests/fixtures/create-new-age-stationary-transfer.toml) and [moving stores](../tests/fixtures/create-new-age-mounted-transfer.toml), including [competing changes and retry](../tests/scenarios/create-new-age-energy-contention.txt) ([#577](https://github.com/devmogged/moddedMC-rust/issues/577))
- [ ] Presentation and controls
- [ ] Remaining real-client checks. [Motor and energiser models](../tests/client/create-new-age-machine-models.txt), [street lighting](../tests/client/create-new-age-live-street-light.txt) and [generator coils](../tests/client/create-new-age-initial-display-light.txt) passed in the isolated 26.3 client.
- [x] Heat Pipes show the released center and a cardinal arm for each connected face, rather than drawing arms along unconnected sides.
  The [local-source Java case](../tests/client/release-multipart-machines.txt) checks facing arms and an isolated center; the [no-source case](../tests/client/release-multipart-fallbacks.txt) checks the iron fallback. The Heat Pump retains the same native model in both installations.

## Create: Central Kitchen
- [x] Cooking Pot package planning and delivery; Mechanical Arm transfers and food portions
- [x] Cutting Board recipe conversion for Deployers and Saws, and stripping byproducts
- [x] Direct and conducted burner heat, active cooking, and release presentation controls
- [x] All five Ponder guides and related guide navigation; Survival/restart and real-client checks ([#2102](https://github.com/devmogged/moddedMC-rust/issues/2102))

## Create: Copper and Zinc
- [x] All six mixing, crushing and milling recipes
- [x] Survival and restart scenarios
- [x] Real-client material models

## Create: Enchantment Industry
- [x] Grindstone draining
- [x] Experience fluids, hatch and basin
- [x] Experience lantern
- [x] Printer books, names, paper, capacity, fluid family, pipes and [client sound](../tests/client/cei-printer-sound.txt)
- [x] [Printer schematics on depots](../tests/scenarios/cei-printer-schematic-normal.txt), including template components, ink cost, a full buffer and [overflow recovery](../tests/scenarios/cei-printer-schematic-after-drop-entity-persist.txt)
- [x] [Printer dyes](../tests/scenarios/cei-printer-dye.txt) from the 16 Dragons Plus mixing pairs, colored names, single-layer banner templates and restart
- [x] BUJA [belt output conservation](../tests/scenarios/cei-printer-belt-normal.txt) and [crash recovery](../tests/scenarios/cei-printer-belt-after-transfer-commit.txt). The printer commits the ink cost, copied schematic and remaining blank together. All four sequenced assemblies in Fabric 2.5.4 require Zenith and its adventure or enchantment module. BUJA has neither. Optional Zenith support remains open.
- [x] Blaze machine lightning, including [failed delivery](../tests/scenarios/cei-machine-lightning-failure.txt) and [crash recovery](../tests/scenarios/cei-machine-lightning-publication-crash.txt)
- [x] [Blaze processing maps](../tests/scenarios/cei-blaze-processing-maps.txt) apply per-enchantment prices and super level caps. Tag order, legacy fallback, same-tick heat, reload and restart retain the admitted result and price.
- [x] [Blaze fuels](../tests/scenarios/cei-blaze-fuel-maps.txt) use the release item and fluid maps and Create's live item drain. Hand use allows a partial fill. A [mechanical arm](../tests/scenarios/cei-blaze-arm-fuel.txt) waits for the whole amount, takes one bottle and keeps its glass. [Recovery checks](../tests/fixtures/cei-blaze-fuel.toml) cover the hand, an existing stack, a free slot and overflow.
- [x] Fabric 2.5.4 [ordinary and template enchanting](../tests/scenarios/cei-blaze-enchanting.txt), [covered super enchanting](../tests/scenarios/cei-blaze-super-covered.txt), [exposed lightning](../tests/scenarios/cei-machine-lightning.txt), [Forger modes](../tests/scenarios/cei-blaze-forger.txt) and optional [Classic](../tests/scenarios/cei-classic-enchanter.txt).
  - [Placement and restart](../tests/scenarios/cei-blaze-owner.txt) preserve the owner's offline counter. The next online completion credits the same stat without replaying earlier events. [Special awards](../tests/scenarios/cei-blaze-special-awards.txt) follow the admitted recipe even if the mode changes. The machine commit and player statistics save separately, so a crash between them can lose credit.
- [x] All 23 Fabric 2.5.4 recipes active in BUJA, plus the two Classic recipes with their feature enabled. Recipes conditional on absent mods remain outside this pack.
  - The [crafting table](../tests/scenarios/cei-ordinary-crafting.txt) makes all five ordinary outputs. The [mechanical grindstone](../tests/scenarios/cei-grindstone-materials.txt) processes all four XP materials, and the [press](../tests/scenarios/cei-enchanting-templates.txt) produces both templates.
  - All three compacting recipes and the [cake chain](../tests/scenarios/cei-cake-processing.txt) ran on powered machines. [Bottling](../tests/scenarios/cei-bottling.txt) covers both XP bottle directions and the exact cake cost. [Crushing](../tests/scenarios/cei-crushing-recycle.txt) uses the direct infested cobblestone recipe even with Recycle Everything installed.
  - The [Farmer's Delight board](../tests/scenarios/cei-cutting-board.txt) cuts one experience cake into four slices in Survival. The native filter disables this recipe without Farmer's Delight.
  - [Blaze smithing](../tests/scenarios/cei-blaze-smithing.txt) covers the bastion template, duplication, Enchanter and Forger. [Classic](../tests/scenarios/cei-classic-smithing.txt) requires its config for the handbook and smithing recipe. The [dependency alone](../tests/scenarios/create-dragons-plus-template-disabled.txt) leaves template loot and copying disabled.
  - [Fluid Hatch](../tests/scenarios/cei-fluid-hatch.txt) covers Survival crafting from copper and an item drain, horizontal placement, filtering, bucket and bottle transfers across a restart, then applying an experience block without changing the attached tank. The [recovery fixture](../tests/fixtures/create-fluid-hatch.toml) checks the held stack, tank, inventory and overflow together.
  - The hatch still lacks portable interface and hose transfers. Sneaking with a held item can bypass the block callback.
- [ ] Client parity. [Static machine bodies](../tests/client/cei-overflow-lighting.txt) retained their baked models and responded to room lighting with New Age installed.

## Create Recycle Everything
- [x] 162 crushing recipes and source tags
- [x] Reassembly recipes and custom items
- [x] Restart and real-client scenarios

## Create: Ultimate Factory
- [x] All 37 recipes and two tags
- [x] Processing and restart scenarios
- [x] Real-client processing and collection

## Create Crafts & Additions
- [x] Crushing Wheels offer the released diamond-to-grit recipe only while the diamond dust item tag has members; changing that tag in a datapack changes the next paid crush.
  The [survival client](../tests/client/createaddition-recipe-conditions.txt) retrieves the alternate output and then original grit from the same wheels after the tag reload.
- [x] Electric motor and alternator
- [x] Wires and energy storage
- [x] Tesla coil and liquid burner
- [x] The Liquid Blaze Burner accepts datapack fuel recipes by type regardless of directory, testing a direct fluid or a sized fluid tag against a plain 1,000 mB stack while spending 100 mB per burn.
  The [Survival client](../tests/client/createaddition-sized-fluid-fuel.txt) pays a lava bucket, gets an empty bucket back and checks the saved tank after each datapack reload.
- [x] The Liquid Blaze Burner empties a compatible held fluid container through its handler and returns the correct remainder, not just the three hard-coded buckets.
  The [Survival client](../tests/client/held-fluid-plans.txt) checks the marked remainder, fuel debit, and independent volume and color refusals. The [mechanical arm](../tests/scenarios/ws4-createaddition-arm-burner.txt) still pays and returns the bucket through its own settlement.
- [x] Native fluids and bioethanol
- [x] Food and stuck integration
- [x] Advancements
- [x] Client parity: effect icons, mechanical crafting
- [x] Girder-mounted Small, Large, and Small Light Connectors show their released backing together with their oriented connector face.
  The [local-source Java case](../tests/client/release-multipart-machines.txt) checks all three face/backing combinations and both registered passive variants; the [no-source case](../tests/client/release-multipart-fallbacks.txt) uses andesite without bundling release geometry.

## Curios API
- [x] Wearing accessories in Curios slots
- [ ] Curios screen and slot configuration. [Native pages](../tests/client/curios-pages.txt) use release bounds and [server overrides](../tests/fixtures/curios-paged.json). [Retired slots](../tests/scenarios/curios-pages.txt) are take-only. [Cosmetic slots](../tests/scenarios/curios-cosmetics.txt) survive restart and follow death rules. A [cosmetic backpack](../tests/client/curios-cosmetics.txt) never opens as a worn bag. Worn models, visibility toggles, slot art and the combined crafting and armor layout remain open.
- [x] Service other ports use to read and swap worn accessories (#2900)
- [x] [Worn attribute modifiers](../tests/scenarios/curios-attributes.txt) apply per slot and index. Removing an item or retiring its slot removes the bonus. Cosmetic copies stay inactive. [Worn bags](../tests/scenarios/sophisticated-backpacks-curios.txt), [collector remotes](../tests/scenarios/storagenetwork-curios-remote.txt), [goggles](../tests/scenarios/create-goggles-curios.txt), [Corpse transfers](../tests/scenarios/corpse-curios.txt) and [Quark recovery](../tests/scenarios/quark-totem-curios.txt) have separate server checks.
- [x] [Per-player slot grants](../tests/scenarios/curios-slot-grants.txt) follow worn providers across restart. Removing a provider returns displaced accessories, including [full-inventory crash recovery](../tests/scenarios/curios-slot-grants-crash.txt). These [generated probes](PORT-IMPORT.md#test-accessory-layouts-across-releases) also run against registered item defaults in the private Cataclysm port.

## Easy Villagers
- [x] Villager pick-up and release
- [x] Trading station and editable viewer
- [x] Station presentation
- [x] Breeder, farmer, iron farm, converter and auto trader blocks
- [x] Integrated survival and replay checks
- [x] Real-client capture, trading, station screens and celebration sounds
- [x] [Resident poses and curing transitions](../tests/client/easy-villagers-converter.txt) and [Creative baby villager](../tests/client/easy-villagers-creative.txt)

## Epic Knights
- [x] Equipment and dye recipes
- [x] [Combat mechanics](../tests/scenarios/epic-knights-combat-effects.txt)
- [x] [Shield wear, blocking and sounds](../tests/client/epic-knights-shield-response.txt)
- [x] [Armor visuals and decorations](../tests/client/epic-knights-equipment-presentation.txt)
- [x] [10.18 release checks](../mods/epic-knights/README.md#release-parity-checks)

## Explorer's Compass
- [x] Paid structure search
- [x] Imported structure starts
- [x] Persistent tracking and worn needle
- [x] Authorized landing

## Farmer's Delight
- [x] Cooking pot recipe book and food effect tooltips
- [x] Cutting board
- [x] Cooking pot and stove
- [x] Skillet, placed and handheld
- [x] Comfort and nourishment effects
- [x] Rich soil, compost and mushroom colonies
- [x] Wild crops and their generation, plus [dispenser fertilization and saved harvest ages](../tests/scenarios/farmersdelight-dispenser-crops.txt)
- [x] Pies, cakes and placed feasts
- [x] Chest loot
- [x] Standard crafting and cooking recipes, including the three configurable crop crates (#18, #3358, #3379)
- [x] Java cookware, food effects and recipe book checks (#18, #2950). Steam timing remains tracked in #2788.

## L_Ender's Cataclysm
- [x] Equipment
- [x] Both waist belts grant two talisman slots. Each worn talisman adds one armor and one toughness. [Native provider checks](PORT-IMPORT.md#test-accessory-layouts-across-releases) passed in isolation and with 33 packages, including player isolation, restart, removal and full-inventory crash recovery. The release-specific files stay in the private port.
- [ ] Bosses and their AI
- [ ] Structures
- [ ] Client parity

## Legendary Monsters
- [x] Encounter block, equipment, recipes and tags
- [x] Chest and creature loot
- [x] Soul Candle [stacking, waterlogging, restart and drops](../tests/scenarios/legendary-monsters-soul-candle.txt), [extinguishing](../tests/scenarios/legendary-monsters-soul-candle-extinguish-parity.txt) and [client model and selection checks](../tests/client/legendary-monsters-soul-candle.txt)
- [ ] Encounter behaviour. The [local package](PORT-IMPORT.md#trace-jigsaw-structures-and-stage-local-templates) includes 17 templates for 11 sets. [Cloudy Temple](../tests/scenarios/legendary-monsters-cloudy-temple-mobs.txt) and [encounters in all three dimensions](../tests/scenarios/legendary-monsters-encounter-structures.txt) have server checks. Collapsed Kingdom and Space Station still need custom generation.
- [ ] Missing mobs and their AI
- [ ] Client parity

## Lootr
- [x] Per-player loot containers
- [x] Conversion and its restrictions
- [x] Durable slot and cursor handling. [Private chest contents](../tests/scenarios/sophisticated-backpacks-lootr-custody.txt) block duplicate backpack recovery until the original is gone.
- [x] Administrative commands
- [x] Comparator strength across all variants
- [x] Release checks for 1.26.43.126 including [End ship chests](../tests/scenarios/lootr-end-ship-chest.txt), [frames](../tests/scenarios/lootr-end-ship-frame.txt), [team claims](../tests/scenarios/lootr-team-viewers.txt) and [Quark chests](../tests/scenarios/lootr-quark-chests.txt)
- [x] [Real-client checks](../tests/client/lootr-multiplayer-claims.txt) for simultaneous claims, split stacks, cart titles and restart

## Musket Mod
- [x] Projectiles and reloading
- [x] Quick Charge
- [ ] Release item models and audio
- [x] Integrated server loading, player join and inventory persistence through restart with the [32-package BUJA set](../tests/fixtures/port-import/buja-integrated.json). Run [the server check](PORT-IMPORT.md#run-the-server-checks-linked-to-a-change) with `--pack-boot` and `--with-pack`.
- [ ] Integrated client and gameplay acceptance

## Nature's Compass
- [x] Paid biome search
- [x] Search history
- [x] Persistent tracking and worn needle
- [x] Authorized landing

## Polymorph
- [x] Crafting and Crafter recipe choices
- [x] Smithing and furnace recipe choices
- [x] Live conflict scan
- [x] Companion recipe chooser
- [x] Conflict visibility and selected recipe outline across restart (#2932)
- [x] [JEI server recipe transfers](../tests/client/jei-server-recipes.txt) for crafting and furnace inputs, including identical crafting results (#2697)
- [x] Exact recipe transfers in the [player grid](../tests/scenarios/polymorph-recipe-transfer.txt), crafting table, [Crafter, smithing table, furnace, blast furnace and smoker](../tests/scenarios/polymorph-station-transfer.txt), including stale menu rejection and saved machine choices
- [ ] Verify remaining optional viewer integrations and compatibility with third-party menus when installed (#2697, #63)

## Quark
- [x] Spawner replacement, obsidian pressure plate and ambient discs
- [x] Building blocks: compressed, wood, stone palettes and variants
- [x] Biome-scoped generation
- [x] Utility item overrides and recipe unlocks
- [x] Auto-walk, Back key and elytra indicator
- [x] Improved Sponges: place a sponge in source water
  - [Survival](../tests/scenarios/quark-water-sponge-normal.txt) consumes one sponge and drains past vanilla range. [Collision, flowing water and offhand checks](../tests/scenarios/quark-water-sponge-guards.txt) cover the hit and payment. [Recovery](../tests/scenarios/quark-water-sponge-before-transfer-retirement.txt) retries the native neighbour update, not the item use. Waterlogged slab drainage still follows the host, which leaves that water in place.
- [x] Double doors and stacked gates
- [x] Vine shearing, ladder extension, water petals, stool use and harvesting
  - [Shearing vines](../tests/scenarios/quark-cut-vines.txt), [extending ladders](../tests/scenarios/quark-ladder-extension.txt), [placing petals](../tests/scenarios/quark-water-petals.txt), [sitting on stools](../tests/scenarios/quark-stools.txt) and [harvesting crops](../tests/scenarios/quark-simple-harvest-crops.txt) have [release handler links](../mods/quark/hook-checks.json).
- [x] Crabs and Endermosh
  - An [expert fisherman](../tests/scenarios/quark-fisherman-legs.txt) rejects plain cod, accepts four crab legs for one emerald and remembers the sale after a restart. [Disabling the trade](../tests/scenarios/quark-fisherman-legs-disabled.txt) leaves only the control offer.
- [x] [Stool seating and comparator output](../tests/scenarios/quark-stools.txt), [placement support](../tests/scenarios/quark-stool-shape.txt) and [stool and trough landings](../tests/scenarios/quark-stool-landing.txt)
  - The 4.1-490 stool override halves the distance passed to its superclass. A filled trough multiplies fall damage by 0.2; an empty trough delegates with the original distance.
- [x] [Piston push and sticky pull](../tests/scenarios/quark-stool-piston.txt) keep the original stool and rider together across a chunk boundary. The [26.3 client check](../tests/client/quark-stools.txt) covers both directions, dismount and comparator reset (#2092).
- [ ] Stool rebound suppression and parity
  - The existing landing scenario samples rebound for a pig and an item. The separate Java rebound override still needs checks for sneaking and exact velocity.
- [ ] Thatch 4.1-490 landing and overlap parity
  - The [release override](../tests/fixtures/port-import/quark-landings.json) reads the Thatch module's damage multiplier. Earlier native fixtures cover [default](../tests/scenarios/quark-thatch-landing.txt), [zero](../tests/scenarios/quark-thatch-landing-0.txt), [one](../tests/scenarios/quark-thatch-landing-1.txt), [disabled](../tests/scenarios/quark-thatch-disabled.txt) and [overlap](../tests/scenarios/quark-thatch-overlap.txt). They do not cover new 4.1-490 gameplay.
- [ ] Scaffolding replacement and returned item
  - The [release field](../tests/fixtures/port-import/quark-scaffold-settings/settings-rules.json) defaults to one bounce. The right-click handler reaches it through two private endpoint helpers. Native replacement still needs permission checks, an atomic held-item debit and displaced-scaffold return, plus sneak, tag and bounded-search controls.
- [ ] Remaining default modules (#2092)
- [ ] Remaining mobs
- [ ] Client parity. The optional [Totem of Holding](../tests/client/quark-totem-curios.txt) spins, restores a worn charm and disappears after recovery. Use the [local model pack](PORT-IMPORT.md#stage-and-check-native-display-models). The [sign trial](PORT-IMPORT.md#check-dynamic-signs) checks all twelve mounts and exercises both Ancient editors.

## Recruits
- [x] Recruitment
- [x] Equipment and combat
- [ ] Full orders and commands
- [ ] Recruit AI
- [ ] Configuration
- [ ] Release and client checks

## Refined Storage

- [x] Mining an item or fluid Storage Block whose cell fits in a carrying item returns its contents on the block itself; upgrading that block at a crafting table preserves its resources, returns the old storage part, and restores the cell when placed.
  [Survival item cell](../tests/scenarios/refinedstorage-storage-block-restart.txt) · [Stock Java fluid cell](../tests/client/refinedstorage/storage-block-upgrade.txt).
- [x] Device recoloring uses the live recipe input tag and copies only the source's block-entity data, including when a datapack adds another eligible input.
  [Native tag extension](../tests/scenarios/refinedstorage-finisher-tag.txt) · [Stock Java three-mod crafting](../tests/client/released-crafting-finishers.txt).
- [ ] A Storage Block whose combined saved resources exceed the native portable-item limit can still be moved and upgraded without losing any contents.
- [x] Controller, disks and grids. [Controller indicators](../tests/client/refinedstorage/controller-state.txt) change at 1%, 30% and 40% charge and recover after a network conflict or restart.
- [x] [Grid item controls](../tests/scenarios/refinedstorage-grid-clicks.txt) for cursor pickup, half and single stacks, deposits to empty cells, shift transfers and the final wireless charge
- [x] [Pattern Grid samples](../tests/scenarios/refinedstorage-request-screen.txt) keep the cursor while building a multi-slot autocrafting recipe
- [x] [Crafting Grid results](../tests/scenarios/refinedstorage-crafting-grid-payout-crash.txt) on the cursor, shift-crafting to inventory, exact disk and external refills, and recovery after a crash
- [x] [JEI crafting transfers](../tests/client/refinedstorage/jei-transfer.txt) into Crafting and Pattern Grids with tag choices, partial stock and full storage
- [x] [Grid search](../tests/client/refinedstorage/grid-search.txt) by original or custom name, stock count, namespace, tag and tooltip, with grouped expressions
- [x] [Grid and Storage Monitor transfers](../tests/scenarios/refinedstorage-grid-external.txt) across barrels and disks with one wireless charge, [crash recovery](../tests/scenarios/refinedstorage-grid-external-crash.txt) and [generated rollback and retirement checks](../tests/fixtures/refinedstorage-grid-external.toml)
- [x] Autocrafting
- [x] Security
- [x] Fluid disks
- [x] [Network bridge](../tests/client/refinedstorage/network-bridge.txt), constructor and exporter. A dyed transmitter keeps its color through inactive, error and active states and restart.
- [x] [Fluid and Portable Grid search](../tests/client/refinedstorage/portable-fluid-search.txt) across item and fluid disks with sorting, saved activity and filtered bucket extraction
- [x] [Wired Fluid Grid single-container exchange](../tests/client/refinedstorage/wired-fluid-containers.txt): Shift-deposit from a carried slot, or left-click to deposit from the cursor or fill a compatible cursor container. A marked pitcher keeps its exact remaining levels, and [the red and blue variants stay separate through restart](../tests/scenarios/refinedstorage-wired-fluid-containers.txt).
- [x] A [same-dimension Wireless Fluid Grid](../tests/client/refinedstorage/powered-fluid-containers.txt) shifts from the exact held inventory slot and pays a compatible cursor pitcher with its own battery. Its last paid cursor survives the inactive screen and cold reconnect.
- [x] A [placed Portable Fluid Grid](../tests/client/refinedstorage/powered-fluid-containers.txt) applies the same single-container gestures to its own disk, pays its own charge, and keeps both the final cursor and the original disk through restart.
- [x] A held Portable Fluid Grid settles registered cursor containers together with the portable item’s embedded disk and battery.
  [Stock Survival](../tests/client/refinedstorage/held-portable-fluid-containers.txt) covers partial typed paint, the last paid cursor, and return to inventory through ordinary disconnect and graceful restart. [Native held use](../tests/scenarios/refinedstorage-held-portable-fluid-containers.txt) covers offhand, stale replacement and same-server rejoin; [file replacement recovery](../tests/scenarios/refinedstorage-held-portable-fluid-recovery.txt) verifies both sides of the save.
- [ ] Fluid Grid right-click deposits up to one released bucket measure and withdraws the released half quantity when the selected resource can fill the cursor.
- [ ] Holding Control (Command on macOS) over a Fluid Grid result lets a compatible carried container deposit fluid instead of filling from the selected resource.
- [ ] With the Fluid Grid cursor empty, an ordinary withdrawal using a plain bucket from player inventory puts the filled bucket on the cursor; Shift puts it in inventory.
- [ ] Fluid Grid withdrawal can consume an empty bucket supplied by the item storage network, rather than by the player.
- [x] [Wired and same-dimension Wireless Fluid Grids fill a plain bucket supplied by digital storage](../tests/client/refinedstorage/fluid-grid-network-bucket.txt). Ordinary clicks pay the cursor and Shift pays a free inventory slot. [Native play](../tests/scenarios/refinedstorage-fluid-grid-network-bucket.txt) proves one whole water measure, a marked-bucket refusal, two disks sharing one Drive, and cold retention of the last paid remote result.
- [ ] Fluid Grids can fill an eligible plain bucket supplied by a native External Storage item inventory instead of a digital disk or Storage Block.
- [ ] Fluid Grid exchanges from stacked or multi-tank containers follow the released remaining-item routing and first-extractable-tank behavior.
- [x] [Bind a Wireless Grid to a wired Grid or Crafting Grid](../tests/client/refinedstorage/wireless-device-anchors.txt) without a fee or depositing the remote itself. It resolves that device on each use; [disconnecting the anchor](../tests/scenarios/refinedstorage-wireless-grid-device-anchor.txt) blocks old requests even while the original Controller stays powered.
- [ ] Wireless access can resolve a bound device in another dimension through a connected, powered Wireless Transmitter in the player's dimension.
- [x] Relay pass-through
- [x] Autocrafter Manager menus
- [x] Interface item and fluid requests, automation and restart recovery
- [x] Storage Monitor item and fluid readouts, front-face transfers and autocrafting requests
- [x] [Controller inventory models](../tests/client/refinedstorage/controller-inventory.txt) for empty, partially charged, dyed and creative items, including a changed capacity and [charge recovery](../tests/client/refinedstorage/controller-charge-item.txt) after mining
- [x] [Portable Grid item charging and empty-cursor Shift extraction](../tests/client/refinedstorage/portable-grid-charge-roundtrip.txt) on a Create Depot. A Tesla Coil pays exactly the battery gain without changing the disk; after restart Shift delivers the original marked stock and pays the extraction fee.
- [x] [Whole-water-bucket Processing Pattern](../tests/client/refinedstorage/autocrafter-fluid-vessel.txt) with one measured fluid input and an item output: ghost samples stay owned, an undersized measure is refused, a blocked job holds its paid water through restart, and the full cauldron produces one bucket that the Importer returns to finish the task.
- [ ] Processing Patterns accept measured fluid inputs and component-sensitive fluid outputs for machine autocrafting without treating their ghost samples as bucket items.
- [x] [Two Never-lock external Processing Patterns share a typed fluid intermediate](../tests/client/refinedstorage/typed-processing-chain.txt) even with a full disk. The west machine and pending receipt survive restart; [the player returns exactly one final bucket](../tests/scenarios/refinedstorage-typed-processing-chain.txt) without storing the intermediate.
- [x] An external Processing Pattern with an item input and both item and fluid outputs credits newly returned amounts of both before unlocking, even when the player requested the item.
- [ ] Measured external Processing Patterns observe their machine-side Autocrafter lock, including pulse, signal, empty-machine and paid output receipt across restart.
  The [paid cauldron](../tests/client/refinedstorage/autocrafter-fluid-vessel.txt) stays locked while full. [Independent providers](../tests/client/refinedstorage/branching-processing.txt) unlock only after their own returns; [the four-provider machine](../tests/scenarios/refinedstorage-branching-processing.txt) also reads real Interface stock. Empty-mode dispatch to an opaque third-party sink is not established.
- [x] Independent external Processing Patterns can return a measured fluid and an exact item in either order; their downstream machine waits for both across restart.
  The [native four-provider job](../tests/scenarios/refinedstorage-branching-processing.txt) holds the exact item first; the [Survival client](../tests/client/refinedstorage/branching-processing.txt) sends water first. In both, only a complete pair reaches the receiving Interface.
- [ ] Longer chains of external Processing Patterns pass their exact typed intermediates between multiple machines across restart.
- [x] A mixed Processing Pattern job can fill a registered tank and feed returned fuel into the correct side of a native furnace while its downstream recipe still needs another fluid.
  A [three-provider Survival line](../tests/scenarios/refinedstorage-typed-processing-chain.txt) now keeps two measured fluid returns in the task across four boots, even with full ordinary fluid storage. Mixed item intermediates, branching dependencies and non-Never lock modes are not covered by this path.
  In a [mixed three-provider line](../tests/client/refinedstorage/mixed-child-returns.txt), the player returns a component-marked item through a real barrel: a lookalike goes to disk, while the matching item reaches the next Interface and survives restart. A returned water measure then reaches the root and one paid bucket completes the job. This does not establish branching dependencies, arbitrary item sinks, or non-Never locks.
- [x] [Whole-fluid output acknowledgement](../tests/client/refinedstorage/autocrafter-fluid-output.txt): a single-fluid Processing Pattern requests one full bucket of water as output. After restart an imported full bucket of lava leaves the task waiting; importing the matching water completes it, with both full measures conserved.
- [x] [Mixed item and fluid processing into an Interface](../tests/client/refinedstorage/autocrafter-mixed-processing.txt): a one-slot receiver takes neither powder nor water. After restart, freeing one actual slot admits both; the player hardens and mines the paid powder and returns one concrete through the Importer to finish that job.
- [ ] Portable Grid refreshes its open item screen when service extraction changes whether it has energy
- [x] Portable Grid ordinary extraction selects the cursor instead of the player inventory; inventory delivery is the separate shift action
- [ ] A held Portable Grid uses the release's modified mouse-wheel gestures over the catalogue and player slots to move one selected item between its disk, cursor, or inventory according to scroll mode.
- [x] [Placed Portable Grid item withdrawals](../tests/client/refinedstorage/portable-grid-placed-cursor.txt) pay ordinary left clicks into the matching or empty cursor and Shift clicks into inventory. One opening pays once; the last powered withdrawal keeps its paid cursor and hides still-stored stock at zero FE.
- [x] [Two Survival players share the open placed Portable Grid's item stock](../tests/client/refinedstorage/portable-grid-live-views.txt): normal paid withdrawals and deposits update each existing screen without a new opening fee. The [native test](../tests/scenarios/refinedstorage-portable-grid-live-views.txt) also checks a stale displayed withdrawal and an actual block replacement.
- [x] An open Portable Grid reports current numeric stored energy after a second player transfers stock or its battery changes, without a new opening.
- [ ] Constructor selects and places a full bucket of network fluid into its facing world cell without consuming it when placement is blocked or a full measure is unavailable
- [x] [Constructor places a whole measure of ordinary water](../tests/client/refinedstorage/constructor-fluid-placement.txt) into facing air or flowing water. A short measure, solid face or existing source pays nothing; a scooped source refills once, and [the paid source and flow recover together](../tests/scenarios/refinedstorage-constructor-fluid-recovery.txt).
- [x] Constructor places stored lava into an eligible cell and plays the released lava-empty sound.
  [Native placement](../tests/scenarios/refinedstorage-constructor-lava-placement.txt), [Nether recovery](../tests/scenarios/refinedstorage-constructor-lava-recovery.txt), and [stock Java](../tests/client/refinedstorage/constructor-lava-placement.txt) cover paid vanilla source/flow into loaded air and the independent falling-lava case, exact cue, no double payment, and cold reload. Waterlogging and replaceable block callbacks are separate.
- [ ] Constructor waterlogs an eligible block without replacing it or changing its other state properties.
- [ ] Constructor water placement extinguishes burning candles and campfires with their native extinguish effects.
- [ ] Constructor handles replaceable blocks as in the release, including the drops when it displaces a replaceable non-liquid.
- [x] Constructor places a paid water source in an ultra-warm dimension rather than applying the player bucket's vaporization.
- [x] A Constructor with the Autocrafting Upgrade requests one whole measure of its missing fluid from a matching Processing Pattern and indicates the running or unavailable task.
  The [stock Survival workflow](../tests/client/refinedstorage/constructor-fluid-autorequest.txt) and [native lifecycle](../tests/scenarios/refinedstorage-constructor-fluid-autorequest.txt) prove one paid upgrade, a single pending whole-water task through restart, and one real source after the player returns the matching bucket.
- [ ] Constructor launches a stored Firework Rocket through its facing side, preserving the selected stack flight and explosion components
- [ ] Remaining client parity, including the original Grid screen artwork, controls and history display tracked in [#46](https://github.com/devmogged/moddedMC-rust/issues/46)

## Siege Weapons
- [x] Projectiles and ignition
- [x] Sounds and inventory
- [ ] Equipment and impact checks
- [ ] Cart removal and recovery
- [ ] Client checks

## Simple Storage Network
- [x] Content and linked storage
- [x] [JEI crafting transfers](../tests/client/storagenetwork-jei.txt) from player inventory and network storage into standard and expanded crafting tables and remotes
- [x] [Search from terminals and remotes](../tests/client/storagenetwork-search.txt) across all pages while keeping the cursor and crafting matrix
- [x] Automation
- [x] [Void Upgrade for imports](../tests/scenarios/storagenetwork-void-import.txt) with filter and stock limits, guarded disposal and [restart recovery](../tests/scenarios/storagenetwork-void-import-crash.txt)
- [x] [Filter and Operation samples](../tests/client/storagenetwork-operation-samples.txt) preserve the carried stack. [Both filter rows, the comparison, limit and redstone gating](../tests/scenarios/storagenetwork-operation-redstone-restart.txt) survive a restart.
- [x] [Import filters from the attached inventory](../tests/scenarios/storagenetwork-filter-import.txt) on filtered links, filtered imports and exports. Keep the first matching count, honor component matching and preserve the originals through restart.
- [x] Durable requester withdrawals and deposits from the cursor and player inventory, including [full-inventory overflow across restarts](../tests/fixtures/storagenetwork-overflow.toml)
- [x] Network Crafting Table and Crafting Remote with a private 3×3 grid, single or full-stack crafting, refill and clear
- [x] Exchange hopper input, output and comparator updates
- [x] Processing cable input and output samples, machine filter import, queue controls and furnace restart recovery
- [x] [Shaped Crafter feeding across crashes](../tests/scenarios/storagenetwork-crafter-feeder-crash.txt) with disabled slots and native redstone crafting
- [x] [Cable removal](../tests/scenarios/storagenetwork-cable-contents.txt) returns installed upgrades and items in transit
- [x] [Processing grids](../tests/client/storagenetwork-processing-menu.txt) with scroll counts, [saved sample positions and cycle reset](../tests/scenarios/storagenetwork-processing-slots.txt)
- [x] [Inventory and Expanded Remotes](../tests/scenarios/storagenetwork-remote-menus.txt) with per-item sorting, shift-click deposits and cross-dimension access
- [x] [Crafting Remote](../tests/scenarios/storagenetwork-remote-crafting.txt) with per-item shift-craft mode, cross-dimension refill and clear
- [x] [Closing a crafting or expanded remote](../tests/scenarios/storagenetwork-remote-drops-crash.txt) drops ingredients at the user, even across dimensions. Placed tables return them to inventory.
- [x] [Catalogue buttons and search focus](../tests/client/storagenetwork-search.txt), [JEI search sync and crafting transfers](../tests/client/storagenetwork-jei.txt), and [per-remote settings](../tests/client/storagenetwork-remote-menus.txt) on the [9×8 and 25×21 stock grids](../tests/client/storagenetwork-catalogue.txt)
- [x] [Receiver status](../tests/client/storagenetwork-receiver.txt) follows the bound Root while the screen is open. The empty upgrade slot shows its hint. Both the Receiver and [Cradle](../tests/client/storagenetwork-cradle.txt) use [release slot positions](PORT-IMPORT.md#generate-menu-dimensions-and-stage-gui-art) for the container and player inventory.
- [x] [Link, import, export and collection filters](../tests/client/storagenetwork-filter-screens.txt) use the release sample grids and button positions. The [operation setting](../tests/client/storagenetwork-operation-samples.txt) supports numeric entry, comparison changes and copying a held item without spending it.
- [x] [Cable upgrade slots](../tests/scenarios/storagenetwork-upgrade-rack.txt) support cursor and shift transfers, preserve components and recover both directions [across forced exits](../tests/fixtures/storagenetwork-upgrade-rack.toml).
- [x] [Edit the Crafter pattern](../tests/scenarios/storagenetwork-crafter-pattern.txt) in the processing cable menu. The preview follows the nine sample cells. Queued and staged recipes stay locked through restart.
- [x] [Storage Cradle](../tests/scenarios/storagenetwork-cradle.txt) with nine removable shulker boxes or [Refined Storage item disks](../tests/scenarios/storagenetwork-cradle-disk.txt)
- [x] Cradle [shared crafting](../tests/scenarios/storagenetwork-cradle-shared.txt), [machine transfers](../tests/scenarios/storagenetwork-cradle-machines.txt), [remote use](../tests/scenarios/storagenetwork-cradle-remotes.txt) and [crash recovery](../tests/scenarios/storagenetwork-cradle-crash.txt)
- [x] [Network Receiver](../tests/scenarios/storagenetwork-receiver.txt) binding, paired chunk loading, Silk Touch recovery and [cross-dimension crafting](../tests/scenarios/storagenetwork-receiver-dimensions.txt)
- [x] [Receiver Exchange and Picker Remote](../tests/scenarios/storagenetwork-receiver-exchange.txt) with conflicting master detection and [remote Cradle crash recovery](../tests/scenarios/storagenetwork-receiver-crash.txt)
- [x] [Receiver import and export](../tests/scenarios/storagenetwork-receiver-cables.txt) for native slots and [mounted boxes](../tests/scenarios/storagenetwork-receiver-cradle.txt), with restart-safe [furnace processing](../tests/scenarios/storagenetwork-receiver-processing-crash.txt) and [shaped Crafter feeding](../tests/scenarios/storagenetwork-receiver-crafter.txt)
- [x] [Builder and Collector Remotes](../tests/scenarios/storagenetwork-receiver-remotes.txt) across dimensions, with split pickups, exact block states and [Cradle crash recovery](../tests/scenarios/storagenetwork-receiver-remotes-crash.txt)
- [x] [Inspect the Network Root empty-handed](../tests/client/storagenetwork-network-inspection.txt) to see potential empty linked slots and counts grouped by connected block type, without counting a double chest twice.
- [ ] Network Root inspection uses the original translated, color-coded chat presentation.
- [x] [Storage Remote tooltips](../tests/client/storagenetwork-remote-tooltips.txt) report the active bound address after binding or re-binding, the Builder Remote's selected block and the Collector Remote's on/off state, and retain these values after reconnect.
- [ ] Previously saved Storage Network Remotes that lack tooltip lines show their saved binding and selection without needing to use or rebind them.
- [ ] [Drawer attack withdrawals](../tests/scenarios/storagenetwork-drawer-attack-custody.txt): tap for one, sneak-tap for up to one stack of the imprinted item, six-tick cooldown per player, and no instant creative break while imprinted.
- [x] Drawer right-click deposits: deposit the matching held stack, or double-click within ten ticks to deposit matching inventory stacks.
  - [Native timing and linked targets](../tests/scenarios/storagenetwork-drawer-bulk.txt); [stock Survival and cold reconnect](../tests/client/storagenetwork-drawer-bulk.txt).
- [x] An ordinary empty-hand right-click on a Drawer leaves the imprint alone and opens no inventory screen.
- [x] Setting or clearing a Drawer imprint plays the released high-pitched note block cue without consuming the sample.
  - [Stock Survival gestures](../tests/client/storagenetwork-drawer-imprint-gestures.txt): sneak-use changes the ghost only; a normal first deposit still pays from the hand.
- [x] Drawer Silk Touch pickup and placement restore the saved item imprint without moving network contents.
- [x] Drawer front renders the imprinted item and the live network total for that item.
- [x] A Silk Touch Drawer item shows its saved imprint in the inventory tooltip.
- [x] Drawer count polling supports the released drawerPollInterval setting (default 10 ticks, range 1-4096).
  In the native server, set `drawerPollInterval` in the `[storagenetwork]` table of `config/storagenetwork/server.toml` and restart.
- [ ] The Drawer casing shows the release model and its original front, side and top textures.
- [x] [Craft and read the Network Guide Book](../tests/client/storagenetwork-network-guide.txt) from one Network Cable and one book, browse its five sections, and reopen it after a restart.
- [ ] Network Guide Book presents the original Patchouli layout, artwork, localized pages and embedded recipe widgets.
- [x] A Drawer placed from an item faces the player, not the clicked support face.
- [ ] Cable facades disguise a cable with the selected block without consuming it, retain the exact appearance and outline through restart, and can be removed with the released Survival gesture.
- [x] A finite remoteMaxRange prevents Inventory, Expanded and Crafting Remotes opening outside the released squared-distance limit; -1 remains unlimited.
- [x] Import and export cable scheduling uses the configurable ioDefaultSpeed base and the released Speed and Slow upgrade ratios.
- [x] Import and export cables align their tick phases to the shared world clock as in the release.
  The [phase scenario](../tests/scenarios/storagenetwork-cable-phase.txt) checks a newly placed cable, shared game time and an installed Speed upgrade before and after its new phase.
- [x] The Exchange item-handler view obeys the configured exchangeBufferSize; a hopper cannot take a compatible stack beyond the visible slots.
- [ ] Native hopper output can enumerate Exchange slots above its current 256-slot limit.
  Set these options in the same [storagenetwork] table as the Drawer interval. The [network settings scenario](../tests/scenarios/storagenetwork-network-settings.txt) exercises the restricted remote, an actual hopper and timed cable transfers.
- [x] Cables treat blocks named in NotallowedBlocks as non-inventory. The [stock Survival case](../tests/client/storagenetwork-link-admission.txt) places both links, hides the excluded stock from the Request Table and leaves it untouched after restart.
- [x] Receiver registration and routine cable and Receiver ticket refresh use chunkLoaderRefreshTicks. The [native cross-dimension case](../tests/scenarios/storagenetwork-link-admission.txt) observes an 80-tick interval and retrieves only the admitted remote stock.

## Small Ships
- [x] Helm and zoom
- [x] Hull breakthrough and destruction, including [wreck cargo recovery](../tests/scenarios/w1-small-ships-wreck-crash.txt). Seven marked diamonds survive three forced stops and another restart as one stack, without a duplicate hull.
- [x] Ground carriage physics
- [x] Ammunition selection
- [x] Dockyard discovery, seating, water and terrain, cargo transfer recovery, and mooring through restart ([#198](https://github.com/devmogged/moddedMC-rust/issues/198))
- [x] Isolated 26.3 client checks for the oak cog hull and sail, patterned banner, fence interaction and wind
- [x] [Dockyard service and launch](../tests/scenarios/w1-small-ships-launch.txt) with a driver seat hit, [cargo](../tests/scenarios/w1-small-ships-cargo.txt) and [passenger cleanup across six hulls](../tests/scenarios/w1-small-ships-hulls.txt)
- [ ] Remaining client checks across hull types and animation transitions

## Sophisticated Backpacks
- [x] Linked storage and [tier upgrades with contents](../tests/scenarios/sophisticated-backpacks-tier.txt). The six tier defaults come from [the release](../mods/sophisticated-backpacks/settings-rules.json).
- [x] Placed backpacks accept and export [component-bearing hopper stacks](../tests/scenarios/sophisticated-backpacks-hoppers.txt) across restart. [Generated crash tests](../tests/fixtures/sophisticated-backpacks-hopper.toml) cover both directions before and after commit and before journal retirement. [Survival Infinity](../tests/scenarios/sophisticated-backpacks-hopper-infinity.txt) keeps its seed after recovery.
- [x] Deposit and Restock move a marked stack between a carried backpack and a Sophisticated Storage barrel. [Sneak use](../tests/scenarios/sophisticated-backpacks-provider-items.txt) keeps the bag in hand across both forced exits. [Generated action tests](../tests/fixtures/sophisticated-backpacks-provider.toml) check both directions with an empty hand and a backpack in another slot.
- [x] Cooking upgrades
- [x] Feeding grants [stew effects and the bowl across restart](../tests/scenarios/sophisticated-backpacks-feeding-remainder.txt). Alchemy supports [custom potion flags](../tests/scenarios/sophisticated-backpacks-alchemy-native.txt), [instant damage](../tests/scenarios/sophisticated-backpacks-alchemy-harming.txt), [splash range](../tests/scenarios/sophisticated-backpacks-alchemy-splash.txt) and [ominous bottles](../tests/scenarios/sophisticated-backpacks-alchemy-ominous.txt).
- [x] Anvil, void, compacting and infinity upgrades
- [x] The [Crafting Upgrade](../tests/scenarios/sophisticated-backpacks-crafting-results.txt) delivers normal clicks to the cursor and shift-clicks to the selected destination. [Ordinary modded inputs and outputs](../tests/scenarios/sophisticated-backpacks-crafting-choice.txt) work alongside recipe choice and returned buckets. The grid refuses modded stacks carrying custom data.
- [x] Installed [stonecutter and smithing upgrades](../tests/scenarios/sophisticated-backpacks-workstation-results.txt) keep the cursor and consume their inputs when the result is taken.
- [x] A backpack accepts shulkers [by default](../tests/scenarios/sophisticated-storage-nesting-defaults.txt). The [restricted configuration](../tests/scenarios/sophisticated-backpacks-upgrade-constraints.txt) rejects them without losing the stack. The importer reads the release defaults for nesting, Inception, carry limits, mob loot and catcher costs.
- [x] Loot and dye
- [x] A placed backpack can [deploy a temporary bed, sleep without rebinding spawn and pack it again](../tests/scenarios/sophisticated-backpacks-sleeping.txt). The [crafting and dyeing](../tests/scenarios/sophisticated-backpacks-sleeping-crafting.txt), [teardown](../tests/scenarios/sophisticated-backpacks-sleeping-teardown.txt) and [deployment recovery](../tests/fixtures/sophisticated-backpacks-deploy.toml) checks cover the upgrade.
- [x] A [carried backpack](../tests/scenarios/sophisticated-backpacks-sleeping-carried.txt) places itself and both bed halves together. Sneak pickup returns the backpack and removes both halves in one transaction. The [two-way recovery check](../tests/fixtures/sophisticated-backpacks-deploy-carried.toml) verifies the original slot and total inventory count against the three blocks.
- [ ] Remaining upgrades, including direct roll and accessory-slot deployment. [Shared constructor arguments](../mods/sophisticated-backpacks/settings-rules.json) now supply tier-specific filter counts, row widths, magnet ranges and advanced Jukebox capacity. [Refill](../tests/scenarios/sophisticated-backpacks-linked-refill.txt), [Magnet](../tests/scenarios/sophisticated-backpacks-magnet-custody.txt) and [Alchemy](../tests/scenarios/sophisticated-backpacks-alchemy-native.txt) have server checks.
  The [bulk Memory and No Sort controls](../tests/client/sophisticated-backpacks-bulk-settings.txt) apply to the whole backpack from any page. A stock Survival check verifies that both selections survive restart and clear across pages without moving or duplicating marked cargo.
  [The Inception switch](../tests/client/sophisticated-backpacks-inception-toggle.txt) pauses nested automation without taking away direct access to a child backpack. It refuses new nesting until enabled again and keeps the switch through restart. The [upgrade shortcut](../tests/scenarios/sophisticated-backpacks-inception-toggle.txt) controls the same installed upgrade.
- [x] Pause and resume the basic Tool Swapper using the installed upgrade toggle.
- [ ] Ender Linker enrollment by secondary inventory click in either cursor direction, and by the original linker-plus-endpoint crafting recipe.
- [x] Crafting with a bound Ender Linker alone clears one linker without clearing the linked inventory or the rest of its stack.
  The vanilla player crafting grid produces one cleared copy and leaves the linked cargo and the other bound units intact (Java 26.3 client fixture).
- [x] Stacked Ender Linkers split off one bound linker when targeting placed storage, with delivery to inventory or the ground when full.
  Survival client inventory/drop/pickup and a two-boot native split/secondary-link regression preserve exact counts, components, and independent group cargo.
- [ ] Ender Linkers show blank, bound, pending and named-target tooltips and use the released sounds and particles for successful and refused linking.
- [ ] Stash items without opening a backpack using a secondary inventory click, both with the backpack on the cursor and with it in a slot.
- [x] Open another player's worn backpack when both server and backpack access settings permit it.
  [Stock Java](../tests/client/sophisticated-backpacks-worn-sharing.txt) verifies rear-body admission, shared cargo, private controls, and cold opt-out. [Survival](../tests/scenarios/sophisticated-backpacks-worn-sharing.txt), [server opt-out](../tests/scenarios/sophisticated-backpacks-worn-sharing-disabled.txt), and [Curios priority](../tests/scenarios/sophisticated-backpacks-worn-sharing-curios.txt) cover the physical carriers and conservation.
- [ ] Worn guest opening follows the rendered torso when the wearer turns their head independently while moving.
- [x] Guests can enter a nested backpack through another player's worn backpack.
  The [stock Survival view](../tests/client/sophisticated-backpacks-worn-guest-nested.txt) enters the physical Inception child, pays four marked items, and returns to the original worn root without showing private settings or upgrades. The [native two-player case](../tests/scenarios/sophisticated-backpacks-worn-guest-nested.txt) invalidates the child when the wearer unequips the root and preserves the owner's exact remaining three through restart.
- [ ] The worn guest view exposes the original linked and ordinary Backpack upgrade and settings menus without exposing the wearer's private template archive.
  The [ordinary worn bag](../tests/scenarios/sophisticated-backpacks-worn-guest-nested.txt) accepts a guest's paid upgrade and Memory selection; the wearer recovers both after restart. On a [linked secondary](../tests/scenarios/sophisticated-backpacks-placed-ender-linker.txt), a guest can install and configure a Refill upgrade without consuming its filter sample, and the primary returns the same marked upgrade after restart. Personal templates and the sharing preference stay private. Guest access to specialized processing and tank screens is still open.
- [x] Save, preview and apply personal backpack settings templates, including numbered and named templates.
  A [stock Survival check](../tests/client/sophisticated-backpacks-personal-templates.txt) saves both kinds, previews a far page, clips a preset when applying it to a smaller backpack after restart, and confirms another player cannot see either template.
- [ ] Use datapack-provided Backpack settings templates and export personal settings templates in the original format.
  A [real Core-format datapack](../tests/client/sophisticated-datapack-templates.txt) adds a public Memory and No Sort preview without exposing personal templates. The Survival player can apply an exact remembered component match to an empty Backpack slot, keep incompatible marked cargo untouched, and use the same settings after restart. Other settings categories, overlay colors and personal export remain open.
- [ ] Client parity

## Sophisticated Storage
- [ ] The shared item-enabled setting controls the availability of cross-mod storage/backpack upgrade recipes independently of whether the other package is installed.
- [x] Magnet upgrade
- [x] Barrels, chests and shulker boxes in all tiers
- [x] Shulker boxes always reject other shulkers. Setting [`containerItemsDisallowed`](../tests/scenarios/sophisticated-storage-nesting-restricted.txt) in `sophisticated-storage/shulker.json` also rejects backpacks unless [`canBePlacedInContainerItems`](../tests/scenarios/sophisticated-storage-nesting-override.txt) is enabled in `sophisticated-backpacks/storage.json`.
- [x] Limited Barrels
  In a [stock Survival check](../tests/client/sophisticated-storage-limited-unlocked-memory.txt), the side menu remembers exact components without locking the barrel. An empty compartment can then restock from the matching carried stack, leaving the other variant alone. [Native checks](../tests/scenarios/sophisticated-storage-limited-unlocked-memory.txt) cover the front gesture and a component-matching hopper offer across restart.
- [x] Controllers and storage I/O
- [ ] Using a tier upgrade on a Storage Controller upgrades its eligible connected storage with the held stack, charges by physical size, and explains why members could not be upgraded without depositing the upgrade.
  A [paid Controller use](../tests/scenarios/sophisticated-storage-controller-tiers.txt) upgrades connected stock and tanks; another player can keep one storage open without blocking eligible neighbors. [Stock Java](../tests/client/sophisticated-storage-controller-tiers.txt) pays for both halves of a double Chest and a nearby barrel, or plays a refusal sound when the hand has only one kit. Linked pairs and compressed storage through the Controller remain unverified.
  [Partition tier upgrades](../tests/client/sophisticated-storage-partition-tier-upgrades.txt) subsequently qualified a paid Compression barrel and a linked double Chest through Gold. After restart the original lower-tier secondary endpoint still pays its marked cargo; the compressed barrel pays its denominations only once. The [native case](../tests/scenarios/sophisticated-storage-partition-tier-upgrades.txt) also exercises direct purchase, refusal of an underfunded pair, and the current 180-slot archive ceiling. Default Diamond and Netherite linked doubles remain open.
  The [upper-tier linked chest case](../tests/client/sophisticated-storage-partition-tier-upgrades.txt) extends those purchases to 216-slot Diamond and 264-slot Netherite pairs. A copper endpoint can take marked items from the final Netherite page after restart without moving stock into either shell. Direct and Controller Storage Tool locks keep ownership intact. The [native case](../tests/scenarios/sophisticated-storage-partition-tier-upgrades.txt) also binds a fresh full-width pair with cargo in its final physical slot; the surviving remote still pays it when the original pair loses a side. A [three-boot compatibility check](../tests/fixtures/sophisticated-storage-wide-compat/old-readwrite.txt) keeps a wide bank closed on the older server while a small linked bank stays writable, then pays the original tagged stacks after switching back. This does not qualify paired machine automation or retroactive repair of previously detached endpoints.
- [x] Packing Tape and Storage Tool
- [x] A stationary Mechanical Drill returns a stocked barrel as one portable item when automatic packing is enabled, preserving the paid inventory and upgrades without also spilling them.
  [Stock Survival](../tests/client/create-drill-packed-storage.txt) pays the marked cargo and upgrade, collects and re-places the packed shell, and withdraws the same eleven diamonds after restart. [Native checks](../tests/scenarios/create-drill-packed-storage.txt) also cover ordinary mining and denied breaks.
- [ ] Placed barrels render the material assigned to each of their seven individual surfaces.
- [x] Stack and filter upgrades
  [Filter by Storage](../tests/client/sophisticated-storage-filter-remembered-contents.txt) admits remembered variants even while the inventory is empty. This lets the matching hopper refill a compartment after a restart without accepting a different marked variant. The [installed Hopper](../tests/scenarios/sophisticated-storage-hopper-remembered-contents.txt) and [Magnet](../tests/scenarios/sophisticated-storage-magnet-remembered-contents.txt) use the same contents rule.
- [x] [Upgrade conversion in both directions](../tests/scenarios/sophisticated-storage-backpack-recipes.txt) with Backpacks and [storage-only recipes](../tests/scenarios/sophisticated-storage-solo-recipes.txt) without it
- [x] [Held tanks](../tests/client/sophisticated-storage-held-cauldron.txt) collect and dispense water and lava through vanilla cauldrons. [Survival checks](../tests/scenarios/sophisticated-storage-held-cauldron.txt) cover the 334 mB top step, offhand use, refused mixtures, an Adventure guard and Nether water. [Recovery cases](../tests/fixtures/sophisticated-storage-cauldron.toml) check the cauldron and one filled result in hand, in inventory or on the ground. With a full inventory, [plain water and lava sources](../tests/scenarios/sophisticated-storage-held-source.txt) can also pay one marked ground tank. [Offhand recovery](../tests/fixtures/sophisticated-storage-held-source.toml) checks all 36 occupied slots by total and both sides of the source transfer. Waterlogged blocks do not use the source-to-air fallback.
- [x] Tanks and fluid routing. The [tank menu](../tests/scenarios/sophisticated-storage-tank-upgrade-menu.txt) edits upgrade slots on the column root. A [refused bucket](../tests/client/sophisticated-storage-tank-config.txt) keeps the held fluid and leaves adjacent blocks dry.
- [x] A [main-hand tank uses directional Storage ports](../tests/client/sophisticated-storage-held-network-dispense.txt) to dispense or collect a bucket across linked reservoirs. A refused port never places the tank; the real Survival client can switch modes and keeps the marked offhand stack unchanged. [Native restart checks](../tests/scenarios/sophisticated-storage-held-network-dispense.txt) also prove exact fluid conservation without mixing.
- [ ] The stock client sends an offhand tank's directional Storage port use when the main-hand item does not consume it. The native offhand transfer works, but normal Java client input has not dispatched the offhand action on these ports.
- [x] A stationary [placed tank has separate fill and drain container queues](../tests/client/sophisticated-storage-tank-container-queues.txt) with take-only results. Pending containers and fluid survive a blocked result, a restart and [paid packing](../tests/scenarios/sophisticated-storage-tank-container-queue-packing.txt); a [partially drained container](../tests/scenarios/sophisticated-storage-tank-container-queue-provider.txt) retains its remaining fluid and components.
- [x] A [stationary tank gauge](../tests/client/sophisticated-storage-tank-gauge-pitchers.txt) fills a single compatible cursor container first or drains it when filling is not possible. It moves at most one bucket per click and [keeps a registered container's components through restart](../tests/scenarios/sophisticated-storage-tank-gauge-providers.txt).
- [x] Sorting
- [x] [Tank columns](../tests/scenarios/sophisticated-storage-tank-columns.txt) share capacity, upgrade together and split on mining. [Packed columns](../tests/client/sophisticated-storage-non-player-tank-tnt.txt) retain their fluids and joined models through destruction, pickup, restart and relocation.
- [x] The [Crafting Upgrade](../tests/scenarios/sophisticated-storage-crafting.txt) saves its 3×3 grid, refills from matching storage stacks before player stacks and recovers a committed craft after a crash. [Recipe selection](../tests/scenarios/sophisticated-storage-crafting-choice.txt) keeps the selected output, returns the bucket to its input cell and honors the shift-click destination.
- [x] Workstation results can [refill from the other chest half and pay the cursor](../tests/scenarios/sophisticated-storage-crafting-pair.txt). With a full inventory, [stacked inputs return a container to the grid and drop the excess](../tests/scenarios/sophisticated-storage-crafting-overflow-normal.txt). [Recovery checks](../tests/fixtures/sophisticated-storage-crafting-overflow.toml) cover the transfer and the dropped item across two restarts.
- [x] Feeding respects [filters and hunger settings](../tests/scenarios/sophisticated-storage-feeding.txt), reads [both chest halves and returns containers](../tests/scenarios/sophisticated-storage-feeding-pair.txt). When storage rejects a bowl, [recovery checks](../tests/fixtures/sophisticated-storage-feeding-return.toml) keep the meal, stew effect and one bowl in the player inventory or on the ground.
- [x] Placed Alchemy [defaults a milk sample to harmful effects](../tests/client/sophisticated-storage-placed-alchemy-milk.txt). Speed alone leaves the milk untouched. Poison triggers the normal milk cure and returns one bucket; [another harmful effect after restart](../tests/scenarios/sophisticated-storage-placed-alchemy-milk.txt) cannot spend the same milk again.
- [x] Placed Alchemy [chooses the first effect's released default for supported long-duration potions](../tests/client/sophisticated-storage-placed-alchemy-activities.txt) and lets players cycle conditions and tune the Hurt threshold. [Survival checks](../tests/scenarios/sophisticated-storage-placed-alchemy-activities.txt) pay one bottle each for sprinting, submersion, catching fire, falling and mining. A drink that started underwater finishes after surfacing, and spent bottles stay spent after restart.
- [x] Advanced placed Alchemy can set whether to match all potion effects, their duration and their amplifier.
  The [Survival editor check](../tests/client/sophisticated-storage-placed-alchemy-selection.txt) refuses a mismatched bottle until the required filters are relaxed; the settings and exact paid remainder survive restart.
- [x] Advanced placed Alchemy can address Players, Entities, or Players and Entities, including a compatible non-player target's bottle return and the golden-apple zombie villager cure.
  The [Survival editor and stock check](../tests/client/sophisticated-storage-placed-alchemy-entity-targets.txt) prove the three modes, an exact glass return and one paid cure after reconnect. A [two-boot native test](../tests/scenarios/sophisticated-storage-placed-alchemy-entity-targets.txt) also follows two paid cures to actual living villagers and rejects a second debit for an already-converting target.
- [ ] Placed Alchemy can trigger native On Fire and Sprinting conditions for non-player living targets without depending on player-only activity.
  The [stock Survival case](../tests/client/sophisticated-storage-placed-alchemy-living-triggers.txt) pays Fire Resistance for a Cow ignited by ordinary fire and Speed for a wild Ocelot sprinting away from a nearby player. The stationary Ocelot and the player do not get dosed in Entities mode, and both glass remainders survive restart. The [native case](../tests/scenarios/sophisticated-storage-placed-alchemy-living-triggers.txt) exercises the same activity conditions; registered mod-carrier coverage remains open.
- [ ] Placed Alchemy accepts instant potions, splash potions, ominous bottles and other effect-bearing consumables from the exact release.
  The [stock Advanced Alchemy editor](../tests/client/sophisticated-storage-placed-alchemy-consumables.txt) gives Honey Bottles the harmful-effect rule and enchanted golden apples the Hurt rule. A paid Honey Bottle removes Poison but leaves Slowness and Speed, and will not drink a different component variant or dose the nearby cow. An enchanted apple is spent only after damage and gives its native Absorption. A [native restart case](../tests/scenarios/sophisticated-storage-placed-alchemy-consumables.txt) keeps the marked cargo and glass remainders in placed Storage, and also exercises the shared consumable decoder on the held Backpack. Tagged removal and other untested custom consumable combinations remain open.
- [x] Placed Alchemy spends one [instant healing potion](../tests/scenarios/sophisticated-storage-placed-alchemy-selection.txt) at the configured Hurt threshold and returns its glass. [Real Survival checks](../tests/client/sophisticated-storage-placed-alchemy-selection.txt) verify a splash reaches a nearby cow but not a distant one, and one of two stored ominous bottles grants Bad Omen III with the other still intact after restart.
- [x] [Cooking profiles](../tests/scenarios/sophisticated-storage-cooking-provider-checkpoint.txt) use release defaults for six upgrades. Manual and automatic smelting resume a saved job with separate speed and fuel overrides.
- [ ] [Basic and Advanced Jukeboxes](../tests/client/sophisticated-storage-jukebox.txt) on placed item storage. [Disc slots and controls](../tests/scenarios/sophisticated-storage-jukebox.txt) use managed inventory transactions. [Small profiles](../tests/scenarios/sophisticated-storage-jukebox-config.txt) keep older over-limit discs take-only. [Recovery](../tests/fixtures/sophisticated-storage-jukebox-disc.toml) checks both the marked upgrade and its nested item. Linked playback anchors and the original playback overlay remain open.
- [ ] The Compression Upgrade presents equivalent quantities in neighboring compression tiers and supports the release's configurable slot ranges and memory filters.
  [Paid installation on an occupied bank](../tests/scenarios/sophisticated-storage-compression-existing-stock.txt) accepts supported already-aligned stock without moving unrelated items. A [stock Survival check](../tests/client/sophisticated-storage-compression-existing-stock.txt) uses the Memory editor first, then drains and refills the same recipe family through a restart; the memory is never stock. Arbitrary partition starts and opaque components remain open.
  The [configured physical bank](../tests/scenarios/sophisticated-storage-compression-configured-width.txt) reads `maxNumberOfSlots` from `sophisticated-storage/compression.json` (3 to 9, default 5). Its installed width survives restart; older saves without a width keep five. A [stock-client check](../tests/client/sophisticated-storage-compression-configured-width.txt) uses the three-slot bank without changing unrelated barrel cargo. Bank start remains fixed and memory-filter templates remain open.
  [Ordinary slots remain usable with Compression installed](../tests/client/sophisticated-storage-compression-ordinary-slots.txt). A Survival player can move marked ordinary stock, then retrieve compressed ice after restart without paying twice or changing the ordinary stock.
  The [full Netherite Barrel inventory](../tests/client/sophisticated-storage-compression-multiple-pages.txt) stays accessible with a paid bank installed. Ordinary cargo on later pages can be moved independently of the compressed stock.
  A [configured crafting reverse](../tests/scenarios/sophisticated-storage-compression-additional-reverses.txt) lets an empty remembered Honeycomb slot admit a paid upgrade, compacts stored stock, and only debits what a receiver accepts after restart. The [Survival menu](../tests/client/sophisticated-storage-compression-additional-reverses.txt) shows both denominations and returns every stored Honeycomb without disturbing ordinary cargo. Explicit lists replace the defaults and never override a normal reversible recipe; custom ratios and nonzero starts remain open.
  [Paid standalone Chest and Shulker menus](../tests/client/sophisticated-storage-compression-menu-families.txt) accept a single upgrade through its normal slot, refuse incompatible stock without payment, and expose the same denominations without a second opening. A [native Survival check](../tests/scenarios/sophisticated-storage-compression-menu-families.txt) keeps the paid upgrade and exact cargo in one portable Shulker through mining, placement and restart; a broken standalone Chest drops its one installed upgrade with ordinary stock. Compression on paired or linked storage remains open.
  [Paid paired Copper Chest menus](../tests/client/sophisticated-storage-compression-paired.txt) show the same denominations from either half, return and reinstall one exact Compression Upgrade, and retain ordinary cargo on both sides through restart. The [two-player native case](../tests/scenarios/sophisticated-storage-compression-paired.txt) mines both orientations: the surviving main half still pays after its old paired menu is invalidated, and a broken main half drops its own stock and one installed upgrade, not the virtual denominations. Stock Java mining is not verified; the existing unmodified spruce double-chest client case also fails at the break on this setup.
  A later [ordinary spruce double Chest stock Survival check](../tests/client/sophisticated-storage-double-chests.txt) now passes that separate mining control. One tap kept each joined half intact without wearing the iron axe; holding broke only the selected half, left the other single, and cost one durability. An adjacent vanilla tripwire still broke on one tap without wear. This does not establish paid Compression or linked-endpoint recovery after a Java break.
  [Multiple paid Compression Upgrades in standalone storage](../tests/client/sophisticated-storage-multiple-compression.txt) have separate physical ranges. Removing one releases only its slots; its neighbor stays at its saved start, and a later installation can reuse the hole. The [native playthrough](../tests/scenarios/sophisticated-storage-multiple-compression.txt) feeds and drains independent families through restart. A blue Iron Shulker and an auto-packed Iron Barrel each retain both paid upgrades and physical stock after mining and placing the portable item.
  **Save compatibility:** [#4148 (103f01cfdc)](https://github.com/devmogged/moddedMC-rust/pull/4148) is the oldest supported rollback for multiple Compression ranges. That version refuses to operate the bank, but ordinary mining returns the paid physical stacks and upgrades; Shulkers and auto-packed Barrels keep them inside the one portable drop. For an older build, stop the server and restore a pre-feature backup, or first use the newer build to place any portable containers and remove *all* Compression Upgrades from each multiple-range container through its menu, confirm the items were returned, then save and stop. Removing just the first upgrade can leave a later bank at a nonzero start.
- [ ] Join and separate ordinary double chests with multiple paid Compression Upgrades, preserving every original wrapper and its physical stock in both orientations.
  [Survival joins and splits](../tests/scenarios/sophisticated-storage-multiple-compression.txt) keep existing ranges on a right-hand primary. When the old chest becomes the left half, its physical stock stays in the tail; the new primary receives the actual marked upgrades in the same slots and allocates fresh ranges. [The stock client](../tests/client/sophisticated-storage-multiple-compression.txt) removes and pays back the second upgrade through the left menu, then withdraws both families through the right after restart. A configuration whose next range would cross from primary into secondary slots is not supported; the upgrade is refused instead of debited.
  **Paired saves:** Both [#4148](https://github.com/devmogged/moddedMC-rust/pull/4148) and [#4147](https://github.com/devmogged/moddedMC-rust/pull/4147) refuse to open or mine either half of a saved multiple-range pair. Return to a paired-capable build before collecting or packing it. Switching back restored the two marked upgrades; one re-placed packed pair paid the original primary gold and separately marked tail cargo. This does not make earlier builds safe for downgrades.
- [x] Join an ordinary chest to a chest that already has a Compression Upgrade installed, preserving its physical stock and one paid upgrade in either orientation.
  [Stock Survival joining](../tests/client/sophisticated-storage-compression-preinstalled-join.txt) keeps the old right partition if it stays primary. Crouch-placing the new right half moves the one marked upgrade, but the old left stock stays in the ordinary second page. [Native cold checks](../tests/scenarios/sophisticated-storage-compression-preinstalled-join.txt) pay nine ice from the newly stocked right bank without spending marked left cargo.

- [x] Use a paid Compression Upgrade and Tier 1 Stack Upgrade together in a standalone Iron Chest, in either installation order, and refuse removal of the Stack Upgrade when the physical stock does not fit.
  The [stock Survival menu](../tests/client/sophisticated-storage-compression-stack-upgrades.txt) keeps 128 Blue Ice, refuses an added item and unsafe removal, then pays a normal 64-item cursor and returns the exact Tier 1 after restart. The [native scenario](../tests/scenarios/sophisticated-storage-compression-stack-upgrades.txt) also checks normal front-held Barrel payment and retained ordinary cargo.
- [x] [Vanilla block hoppers](../tests/scenarios/sophisticated-storage-compression-hopper-routing.txt) feed ordinary slots of a Compression barrel as well as its bank. A receiving hopper can take a virtual ice denomination or marked ordinary cargo after restart; it only debits what actually fits.
- [ ] Enroll an unplaced Storage item into the shared bank using an Ender Linker and the released item compatibility check; refuse a secondary item that already contains cargo or upgrades.
- [ ] An Ender Linker joins placed Storage endpoints to one shared inventory, settings and upgrades, including access when the primary is not loaded.
  A [Survival barrel and spruce chest](../tests/scenarios/sophisticated-storage-linked-endpoints.txt) share marked stock, a paid Filter Upgrade and sort order between two open menus. Mining and replacing the barrel does not spill bank stock. After restart, the chest remains usable while the barrel is unloaded. Limited, paired, and shulker endpoints, extended linked automation, cross-dimension moves, and full-inventory link handling remain open.
  The [placed Shulker endpoint case](../tests/scenarios/sophisticated-storage-linked-shulkers.txt) now carries the box's color and membership when moved, rather than a copy of the bank. The [Survival client](../tests/client/sophisticated-storage-linked-shulkers.txt) needs physical lid clearance and follows the primary bank's nesting rules from either shell.
  [Ordinary hoppers and a connected Controller](../tests/scenarios/sophisticated-storage-linked-automation.txt) can feed and drain that standard bank, including with its primary unloaded. A paid Hopper Upgrade operates at the primary only, including after reload; the [stock Survival menu](../tests/client/sophisticated-storage-linked-automation.txt) shows live arrivals and preserves the upgrade through the cold payout. Entity inventories and destructive Void routing remain open.
  [Paid primary-only tier growth](../tests/scenarios/sophisticated-storage-linked-tiers.txt) upgrades the same bank without retiering its secondary shell. The doubled Basic-to-Iron capacity, marked cargo, installed filter and sort setting survive relocation and cold access from the unchanged secondary.
  [Equal-width linked Limited Barrels](../tests/scenarios/sophisticated-storage-linked-limited-barrels.txt) share their face compartments, Memory filters and bulk transfers. Each shell keeps its own label color, as shown by the [stock Survival check](../tests/client/sophisticated-storage-linked-limited-barrels.txt). With the primary unloaded after restart, one front click still pays one exact marked item, including a ground payout when every inventory slot is full.
  [Linked Iron Chest pairs](../tests/scenarios/sophisticated-storage-linked-pairs.txt) bind from either half, reject a stocked secondary without taking its linker, and expose the stock from both original halves. After mining, moving the primary pair, and restarting, the secondary still pays the exact marked items. The [stock client](../tests/client/sophisticated-storage-linked-pairs.txt) opens all four halves and reads both pages before the cold withdrawal.
- [ ] Breaking either side of a linked primary double chest yields one re-placeable double endpoint; breaking a linked secondary leaves one ordinary drop and a working single endpoint, including destruction without a player.
  The native player can mine either role, and non-player destruction of the primary returns one double item. Stock Java can mine the non-instant right-side carrier; the left-side carrier does not complete Survival mining. Secondary non-player destruction, paired native automation, and paired capacities above 180 slots remain open.
- [ ] Storage Memory Settings supports selecting and clearing slot ranges in bulk, the release?s original settings tab, and the memory editor on paired storage.
  The [stock Survival editor](../tests/client/sophisticated-storage-unlocked-slot-memory.txt) already remembers an occupied slot in unlocked single-cell storage by item or exact components. [Hopper checks](../tests/scenarios/sophisticated-storage-unlocked-slot-memory.txt) cover exact matching and saved empty slots.
  [Bulk editing across both halves](../tests/client/sophisticated-storage-paired-bulk-memory.txt) remembers actual stock and clears both banks without moving the items. A [Survival-placed double chest](../tests/scenarios/sophisticated-storage-paired-bulk-memory.txt) routes items to its far remembered slot after restart.
- [x] Save, preview and apply personal Storage Memory and No Sort templates (numbered and named).
  The [stock Survival case](../tests/client/sophisticated-storage-personal-templates.txt) previews both halves, checks that templates are private to each player, and applies a saved preset to a smaller paired chest after restart without moving cargo.
- [ ] Load the original datapack Storage settings templates and export personal templates in the original format.
  The [shared Core-format loader](../tests/client/sophisticated-datapack-templates.txt) applies Memory and No Sort from an enabled datapack; an incompatible occupied stack is not selected or moved, and out-of-range targets are clipped. The [native case](../tests/scenarios/sophisticated-datapack-templates.txt) also verifies that a preview from a disabled resource generation cannot apply. Other settings categories, overlay colors and personal export remain open.
- [ ] Original No Sort slot-color overlays and template preview in Storage settings.
  [No Sort selections](../tests/client/sophisticated-storage-no-sort.txt) keep occupied and empty slots in place, retain selections through restart, and can be selected or cleared in bulk. They are independent of Memory filters. An [empty Survival shulker](../tests/scenarios/sophisticated-storage-no-sort-shulker.txt) keeps its selected slot through mining, pickup and placement.
- [ ] Installed Hopper Upgrades transfer items to and from eligible adjacent automation entities as well as block inventories.
  A [paid Advanced Hopper in a barrel](../tests/scenarios/sophisticated-storage-hopper-vehicles.txt) pulls marked cargo from an adjacent Chest Minecart and only fills the available room in a Hopper Minecart. A full block inventory takes precedence. In the [stock Survival menu](../tests/client/sophisticated-storage-hopper-vehicles.txt), the leftover stack survives restart and is paid into an Oak Chest Boat, ready for a player to take. Linked banks, ridden vehicles, deferred/private loot and custom automation providers remain open.
- [ ] Remaining upgrades and settings. [Generated defaults](PORT-IMPORT.md#generate-release-settings-and-verify-saved-slots) cover all 48 block variants, six [filter families](../tests/scenarios/sophisticated-storage-filter-counts.txt) and [both magnet ranges](../tests/scenarios/sophisticated-storage-magnet-range-config.txt). [Inventory](../tests/scenarios/sophisticated-storage-item-inventory-slots.txt) and [upgrade](../tests/scenarios/sophisticated-storage-item-upgrade-slots.txt) checks cover overrides and existing saves.
- [ ] Full client screens. The stock tank menu shows the column amount and capacity. The original fluid-container queues and cursor interaction with the gauge remain open.

## Steam 'n' Rails
- [x] Handcars
- [x] Fifteen track materials with crossings
- [x] Locometal blocks and recipes
- [x] Conductor's Cap
- [ ] Conductor entities
  - The [wireless conductor](../tests/scenarios/railways-seated-wireless-conductor.txt) drives and brakes in both directions, takes a junction after restart and yields to a player or an active schedule.
- [ ] Paint and connected textures
- [ ] Additional gauges
- [ ] Rolling stock and schedules
  - [Folding Locometal doors](../tests/scenarios/railways-mounted-folding-doors.txt) move together, preserve the open state across restart and return both halves on disassembly.
  - [Chunk Loaded](../tests/scenarios/railways-chunk-waits.txt) waits across a restart, then releases the train when a player returns to simulation range. Use `powered | railways:loaded & delay 3s` for a [timed alternative](../tests/scenarios/railways-wait-alternatives.txt). Waypoints and the redstone link instruction remain open.

## Veggies Delight
- [ ] Wandering trader pool and payment
  - The locked 1.9.3 Java release adds eight [fixed sales](../tests/fixtures/port-import/veggies-settings/wandering-sales.json) to the generic pool when its [trade flag](../tests/fixtures/port-import/veggies-settings/settings-rules.json) is on. A native package still needs to bind the items and test the disabled pool, Survival payment, offer usage and restart.
- [ ] Farmer trades and payment
  - The [farmer trade flag](../tests/fixtures/port-import/veggies-settings/settings-rules.json) guards a separate handler. Its profession-specific lists and offer factories still need review, native wiring and gameplay checks.

## Waystones
- [x] Placement and travel
- [ ] Release port public distribution (#16)

## Saints Dragons
- [x] Species, riding and combat
- [x] Rigs and screens
- [ ] Movement
- [ ] Perception
- [ ] Breath and projectiles
- [ ] Abilities
- [ ] Family and configuration
- [ ] Visual parity
