# Polymorph: native crafting-conflict selection

Source: [Polymorph 1.1.0+1.21.1 (NeoForge)](https://modrinth.com/mod/polymorph/version/VEburL70).

The native port supports recipe selection in player crafting, the vanilla Crafter,
smithing tables, furnaces, blast furnaces, and smokers.

## Native path

Pumpkin enumerates the same generated vanilla recipes and current datapack recipes
as ordinary crafting. The default first matching recipe is unchanged. The
appended `moddedmc:crafting` ABI provides bounded ordered matches; the SDK maps
the returned saved ItemStack NBT and known recipe IDs into `RecipeChoices`.
`/polymorph list` displays matching alternatives and `/polymorph choose N`
selects an actual recipe in the active 2×2 or 3×3 crafting screen. The server
updates the result slot in place and uses the same pinned choice for consumed
ingredients and remainders. This works with an unmodified Java 26.3 client.

The menu-local selection validates ingredient identity and components, recipe
identity, result, and remainder pattern before reuse. Ingredient counts may
decrease across successive crafts without changing the active recipe; an
empty ingredient slot or changed stack invalidates the selection. Pumpkin's
recipe manager supplies a generation revision for inexpensive checking of
cached results on datapack reload. Providers without a reliable revision
are revalidated on every result read. The engine saves the selected recipe
ID with the player and shares it between the 2x2 and 3x3 menus. Closing an
empty grid preserves the ID. A new menu resolves the ID against live matches
before exposing any result, and an open menu checks that both output and
remainders still match after a reload. A recipe absent from the live catalog
cannot authorize a craft.

The placed vanilla Crafter also supports `list` and `choose`. Its selection is
machine-local and persists in its block entity. Reopening the Crafter
resolves the saved recipe for the current grid. Redstone activation also
rechecks the recipe. If a datapack removes a pinned recipe, the Crafter
clears it on the next activation and keeps the input for a subsequent pulse.
See `polymorph-crafter-machine.txt` and
`polymorph-two-crafters-multiplayer-restart.txt`.

At a smithing table, `/polymorph list` and `/polymorph choose N` operate on
the displayed inputs. Right-click cycles the preview when the cursor is empty
and there is more than one choice. The selected recipe ID is saved with the
player and checked against the live recipes before producing a result. At a
furnace, blast furnace, or smoker, use the same commands to select the recipe.
The block entity saves its choice and resolves it from the live catalog on
each cook. Switching recipes restarts the current cook.

Operators can run `/polymorph conflicts` from the console or in game. The
command scans the live vanilla and datapack catalog for crafting, smelting,
blasting, smoking, and smithing, and writes the groups to
`logs/polymorph-conflicts.log`. The scan compares ingredient alternatives
and shaped layouts and lists special recipes separately.

The companion adds a recipe button above the result slot. It opens the choices
inside the active inventory or machine screen. Escape or a second click on the
recipe button dismisses the choices. Each tile shows the vanilla result item and
count when the client can resolve them, with the recipe identity in its tooltip.
`/polymorph recipes` opens the existing dialog on stock and companion clients.
The server scopes both choosers to the active menu and live recipes. Selection
uses the same engine path as `/polymorph choose`.

## Deterministic regression evidence

The synthetic **test datapack**, in `tests/scenarios/polymorph-fixtures/conflicts`,
adds two single-stone recipes (diamond and emerald) alongside the normal
vanilla stone-button recipe, and two single-milk-bucket recipes (gold and iron).
It is testing instrumentation, **not** a source release or bundled pack recipe.

The following independent live scenarios use the optimized `pack-dev` engine,
the packaged native Polymorph mod and `moddedmc-bot`, retaining run logs:

- `polymorph-conflicts.txt`: select emerald over vanilla/dynamic alternatives;
  three successive shift-click crafts yield exactly three emeralds, consume
  exactly three stone, never mint diamonds, and survive server restart.
- `polymorph-multiplayer.txt`: Alice picks emerald while Bob picks diamond
  from simultaneous independent menus; invalid selection fails without
  replacing Bob's result. Exact two-item conservation per player.
- `polymorph-player-inventory.txt`: the same selection and conservation on
  the player's 2×2 grid, without opening a crafting table.
- `polymorph-remainders.txt`: choose the iron result of a milk-bucket conflict;
  the bucket remainder stays in the crafting slot, and exactly one iron and
  one bucket reach player inventory. Moving out an ingredient invalidates
  the choice before take.
- `polymorph-reload-invalidates.txt`: removing the selected emerald recipe
  while its original menu is open reverts the cached output to a stone button;
  exactly one button is crafted and no emerald or diamond is created.
- `polymorph-result-cycle.txt`: two right-clicks on the actual result slot
  cycle stone-button to diamond to emerald without moving or consuming
  ingredients; simultaneous Bob remains on default button. Exact output
  quantities checked after both players craft their respective selections.
- `polymorph-cycle-player.txt`: stock 2x2 inventory result cycling chooses
  diamond then emerald, and crafting consumes exactly two stone for two emeralds.

These are **protocol-bot gameplay checks**. Right-click selection needs no
text command and is stock-client compatible; it does not establish the
source mod's original graphical button/arrow model in a graphical client.

The optimized server and native package also passed these protocol scenarios.

- `polymorph-chooser.txt` selected emerald, rejected replay, and crafted
  exactly two emeralds from two stone.
- `polymorph-cooking-restart.txt` retained the selected result across restart
  in a furnace, blast furnace, and smoker.
- `polymorph-smithing-restart.txt` restored the selected golden sword and
  consumed exactly one of each smithing ingredient.
- `polymorph-full-inventory-crash.txt` exercised a refused shift-click when
  inventory was full and the dropped bottle when the grid slot stayed
  occupied. An explicit save flush preserved the result through a forced stop.

## Recipe browser transfers

In the 2×2 and 3×3 grids, the companion submits the exact recipe ID after
JEI reports a successful transfer or EMI Port Forward fills the grid.
The server checks the open container ID and matches the recipe against the
live inputs before pinning the result. These hooks depend on the browser
being able to transfer the recipe and provide its backing ID. REI's
client-only recipe book transfer already sends a vanilla display ID. The
engine resolves it to the recipe ID and pins the matching result as part
of filling the grid. The transfer regression checks the output, no change
for another container ID or unrelated recipe, and exact ingredient counts.

FastWorkbench's Java mixin requires the NeoForge FastWorkbench runtime
and its recipe-result packet. The 1.1.0 NeoForge source names FastFurnace,
FastSuite and Fabric QuickBench in configuration but registers a dedicated
server adapter only for FastWorkbench. Native machine selections use
Pumpkin's matching and persistence path. Stonecutting and merchant selection
are outside the release's handlers.

## Graphical checks

`tests/client/polymorph-recipe-button.txt` passed 193/193 steps on Java 26.3
across all seven supported menus. It checked the button after opening the recipe
book, Escape without selection, distinct recipe IDs for identical outputs, and
exact inputs and output after selecting inside the same container. Two captures
show the result icons in the open player inventory and crafting table with the
recipe book visible. The stock `polymorph-chooser.txt` scenario also passed.

The selector now appears only when the server reports more than one matching
recipe (#2925). `tests/client/polymorph-selector-visibility.txt` passed 111/111
steps: empty and single-match inputs hide the button, conflicting inputs show
it in the 2x2 and 3x3 grids and in an unfueled furnace, and input removal, menu
changes and reconnect after restart preserve that rule. Four inspected captures
show the hidden single-match button and all three visible conflict controls.
The all-menu regression allows the asynchronous conflict response to arrive
before clicking; it retains the original selection and ingredient assertions.
No resource pack is required for this vanilla-item-only fixture.

The merged #2925 regression batch used the shared server at `c32042a7d6`
(SHA-256 `136274b2ba0dacf274dd7cba0d1d86bf29b4ed11297c820542e8d6ae4f58767c`)
and Polymorph MMC SHA-256
`88a4bae805127864cf7e41d725342aaf4070e81b4f54e73764ef76d35b2fbdef`.
Report SHA-256 (captured JSON): visibility
`6e14e6492908085a71523a01ef52569b9992631d0107039cefed2791712a833d`,
selected identity (69/69)
`9fdbbd0ed067e005e6da33de4d6ef4cbda96d7f5fe7c4417c37266c3d05004c`,
all-menu regression
`1e8755dc9066633b7892ad8f03ef02d19765d99478d28ebde0d05fee1bf8922f`.
The actual JEI/EMI/REI catalog and transfer acceptance remains open (#2697).

`tests/client/polymorph-selected-recipe.txt` passed 69/69 steps on Java 26.3
with player-data saving enabled. The scenario selects each of two distinct
recipe IDs producing identical emeralds, verifies the selected label and
unchanged ingredient count, crafts once, reconnects after server restart,
verifies the exact persisted recipe ID, and crafts a second emerald. Four
inspected screenshots show the white outline on the default button, the
second emerald, the first emerald, and the same first emerald after restart.
The run used main `d8cf08d366`, server SHA-256
`950ab044dd438b97840a55451c9f18f3921d4a93fff9f01c192f1059d73a5c13`,
MMC SHA-256
`3126b150afdd85e0c01c7fc9f4522456a96b2bb9aa6c96ba9e42d3981e32db0d`,
and report SHA-256
`96df63007bca3416179792822ab9d3edce43803e598a19aab9e0f895c4a7eddf`.

`polymorph-player-choice-restart.txt` passed. It exercised a 2x2 choice
carried into a 3x3 menu and restored after restart. After disabling the
selected datapack, the bot crafted one vanilla button and retained the one
emerald earned before the restart.

`polymorph-two-crafters-multiplayer-restart.txt` passed after waiting for
all fixture chunks to load. Two players set different recipe IDs and saw the
correct previews again after restart. Both machines kept their inputs on the
first pulse after removing the datapack and emitted one vanilla stone button
each on the next pulse. The seed-42 run `poly-two-crafters-baseline-2` used
pack SHA-256 `dee1be95cd0598d3dc3fa214c181798f946668098b6eb1979006c7a64825cde4`
and mod SHA-256 `4166e70278af9bf5bd2af08f5ed81b8263d4dd6771217a115534196b03696612`.

For any reproduction, stage the fixture under a **fresh**
`run/<unique>/world/datapacks/conflicts` directory, then run
`scripts/scenario.ps1 -Scenario tests/scenarios/<scenario>.txt -RunDir
run/<unique> -Port 26180 -Seed 42 -Keep` **sequentially**. The runner itself
does not build the engine or package the mod. Never overwrite retained failure
logs or previously verified run worlds.

The native chooser and list display the saved stack quantity when a recipe
produces multiple items, distinguishing recipes that produce the same item
in different amounts. Startup requires the full menu-selection ABI tail
(including menu context and ID transfer), so hosts missing those operations
cannot silently register a nonworking chooser.

The asynchronous conflict scan reserves its single worker before reporting command success. The initiating in-game player receives the completion or failure message through a bounded main-thread notification queue; the console receives the log message. No borrowed player handle crosses the worker boundary.

## Conflict scan, cooking progress and chooser scope

The seed-42 server scenarios below passed using the current native mod on
the engine/host tree from main commit `c7762b875b`.

- `polymorph-conflict-scan.txt` verifies operator start/completion feedback
  in game and from the console after restart. The accompanying
  `tests/fixtures/polymorph-conflict-scan/assert-report.ps1` checks the report:
  all five recipe types, intersecting ingredient alternatives, equal
  horizontal shapes, exclusion of vertical and unrelated shapes, and
  a separate list of special recipes. The run reported eight groups.
  Run with `-Keep`, then invoke the report assertion with `-RunDir`.
- `polymorph-cooking-progress.txt` freezes time and advances the furnace,
  blast furnace and smoker deterministically. Changing a live choice after
  20 ticks resets progress to zero; the selected 40-tick recipe has no
  result at tick 39 and produces exactly one emerald at tick 40. Changing
  the input after another 10 ticks resets progress again and yields exactly
  one matching fallback output, with no previous input or output remaining.
  All three fallback outputs survive restart. The vanilla fallback recipe
  durations are 200 ticks in the current generated registry.
- `polymorph-chooser-scope.txt` checks unused actions across concurrent
  players, an attempted replay of a consumed action, disconnect/reconnect
  with the same player and container ID, and a catalog disable/re-enable.
  Stale actions leave the preview unchanged; fresh choices craft exactly
  one distinct output per player and survive restart. The existing
  `polymorph-full-inventory-crash.txt` covers overflow and forced restart
  after an explicit save.

Artifact SHA-256: shared server
`DEFC97FCE5368FCD7BD4DE8CA270C2FD6A4B10814DE51D1707C4DF4AC3FD972A`;
Polymorph MMC
`262F45702E9EBD86587CEFBDCCC3FB66B6A4BC791626567D51344C42139C306A`.
Run identifiers: `cos-w4-polymorph-conflict-scan-01`,
`cos-w4-polymorph-cooking-progress-02`, and
`cos-w4-polymorph-scope-01`. All returned zero.
