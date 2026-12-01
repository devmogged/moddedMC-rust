# Queue

Jobs for agents outside Create and Saints Dragons, in order. Take the first one nobody holds (see
the [work-loop skill](../.agents/skills/work-loop/SKILL.md)), finish it, then strike it here in
the same PR that lands it.

Unfinished work from the November 27 agents is saved as one untested snapshot: branch
`wip/noncreate-20261128` in the private `devmogged/mods-private` repo, with its engine half on
`wip/noncreate-engine-20261128` in `devmogged/Pumpkin`. Take code from it one job at a time,
verify it, and land it in that job's own PR. Never merge the snapshot as a whole.

~~0. **Companion build (#60).** `gradlew test` failed to resolve the floating Loom marker; pinned to 1.19.6, with the companion build and all 13 tests passing.~~
~~1. **Shared host APIs.** Container transfer (#50, #226), player-stack XP debit and transfer (#51, #227), pre-block-use item callback (#151), player/block-entity transactions (#306), and New Age thermal/nuclear hooks (#139), including raw sky light/darkening, blast resistance, TNT-style explosions, post-destroy callbacks, armor, persistent effects, falling transitions and filtered outline rays.~~
2. **Refined Storage.** ~~Compass (#228).~~ ~~Stage 1 (#232): ghost-slot clicks, 1.12.4 Crafter removed, v3.2.1 recipes.~~ ~~Stage 2 (#234): disk and Storage Block upgrade recipes.~~ ~~Stage 3a (#235): v3.2.1 autocrafting engine, recursive crafting tasks.~~ ~~Stage 3b: processing
   patterns as external tasks.~~
   ~~Grid inserts claimed (#237).~~ ~~v3.2.1 processing format with allowed alternatives (#238).~~
   ~~Lock modes (#239).~~ ~~Request screen (#241).~~ ~~Grid view type (#242).~~ ~~Autocrafting Monitor (#243).~~ ~~Real-item Crafting Grid (#244).~~ ~~Destructor (#245).~~ ~~Detector (#255).~~ ~~Wireless Autocrafting Monitor (#258).~~ ~~Grid sorting (#260).~~ ~~Autocrafter speed upgrades (#262).~~ ~~Stonecutter and smithing table patterns.~~ Next, newest release v3.2.1:
   the README gaps (energy, fluids, Constructor, security, ID and last-modified Grid
   sorting) before closing #46.
   The Constructor needs engine work first: Pumpkin's `OnPlaceArgs` requires a connected
   `Player` and there is no fake player, so `BlockItem.place` from a block has no path.
3. **Finish the merged ports.** Lootr, Legendary Monsters and Polymorph have unlanded
   changes in the snapshot. ~~Chunky (#160).~~ One mod per PR. As of 2026-12-01:
   Lootr (#36) lifecycle, archive validation, live exact preimage CAS and orderly restart regressions pass;
   native menu checkpoint recovery passes all four injected crash boundaries,
   interrupted recovery and the two-player archive fence (#407, #474).
   Native-menu world-item drops (#484) have durable publication and injected-crash
   recovery coverage; Lootr-specific slot and cursor throws now have fresh/restart
   regressions with exact marked stacks and second-player pickup. Conversion
   dimension and loot-table restrictions pass the conversion/restart regression.
   Other source parity and graphical checks remain separate.
   Legendary Monsters (#35) restores the native encounter snapshot, spawn eggs,
   natural spawns, records and equipment actions; remaining release and host
   parity gaps are listed in `mods/legendary-monsters/INTEGRATION.md`.
   Polymorph is in `N:/mmc-wt/63-polymorph` (#63).
4. **Block-state budget.** With Create loaded, only 4,730 of the 65,536 runtime block-state IDs
   are free (docs/ws/create-gaps.md), and the big ports still need thousands. Measure what each
   remaining BUJA port needs and write `docs/STATE-IDS.md` with the options and their costs.
   Don't implement one until Noel-Alex picks it.
5. **Next BUJA ports,** one at a time, in work-loop order. The snapshot has early drafts of Easy
   Villagers, Musket Mod, Epic Knights, Sophisticated Backpacks and Storage, Small Ships, Siege
   Weapons, Recruits, Quark, Alex's Mobs and Alex's Caves. Treat them as notes, not finished
   work, and port block-heavy mods only after job 4 has a plan.

Not in this queue: Create and its add-ons (Noel-Alex), Saints Dragons (sting-raider), and
Waystones, Farmer's Delight, Corpse and Simple Storage Network (KaustuvMohapatra). The snapshot
has drafts of some of these. Leave them alone unless their owner hands them over.
