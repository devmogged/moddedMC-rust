# Attribution and license

This port adapts the MIT-licensed [Create More Recipes](https://github.com/iglee42/create-more-recipes) by iglee42, targeting its `1.2.1-fix1` NeoForge 1.21.1 release.

- Java behavior reference: source branch `1.21.1`, commit `79cc098`.
- Data reference: the actual `Create More Recipes-1.21.1-1.2.1-fix1.jar`, extracted locally into the ignored `cache/ws4/` directory.
- Code, crafting recipe, loot tables and item tags in this port: MIT.
- No textures, sounds, models, Minecraft JARs or downloaded mod binaries are committed. To see original assets with a stock client, supply a legal local copy of the original addon jar in `MODDEDMC_ASSET_JARS`.

See [the mechanics checklist](../../docs/MECHANICS.md#create-more-recipes) for port coverage.
The [cooler capture checks](../../tests/fixtures/cmr-cooler-capture.toml) cover Survival
root removal, clicked-hand debit and filled-cooler delivery as one transaction.
Creative keeps the empty cooler as in the release; its no-debit path is
outside that transaction.

The [spawner checks](../../tests/fixtures/cmr-cooler-spawner.toml) cover the separate
[EmptyCoolerBlockItem.useOn path](https://github.com/iglee42/create-more-recipes/blob/79cc098ec7cf7e457c9c1433c8543d76c9355010/src/main/java/fr/iglee42/cmr/cooler/EmptyCoolerBlockItem.java#L45-L98).
The spawner stays in place. One Survival input is replaced in the clicked
hand. A stack of inputs uses a server-validated ray exchange, which journals
an overflow drop together with its debit. The slot-only outcomes are ordinary
inventory edits, not journal claims. The [guard scenario](../../tests/scenarios/cmr-cooler-spawner-guards.txt)
checks rejected clicks, distinct components in both hands, Creative reuse
and the spawner's saved type and delay. These native cases use `SpawnData`,
not weighted spawn-potential persistence.

The [Smithing Press automation scenarios](../../tests/fixtures/cmr-smithing-automation.toml)
exercise the [release's two sided one-slot handlers](https://github.com/iglee42/create-more-recipes/blob/79cc098ec7cf7e457c9c1433c8543d76c9355010/src/main/java/fr/iglee42/cmr/autosmithing/SmithingPressBlockEntity.java#L42-L55).
Vertical transfers use the template bank and horizontal transfers use the
addition bank. The manual recipe-role checks do not restrict automation.
The server journals a native hopper, dropper or hopper minecart together
with the press. This does not change the contracts for other mod callers.

The [Block Spout](https://github.com/iglee42/create-more-recipes/blob/79cc098ec7cf7e457c9c1433c8543d76c9355010/src/main/java/fr/iglee42/cmr/blockspout/BlockSpoutBlockEntity.java#L51-L111)
has one 1,000 mB tank. The released [grass recipe](resources/data/cmr/recipe/block_spouting/grass_block.json)
uses 500 mB of water on dirt two blocks below. The
[checkpoint](../../tests/fixtures/cmr-block-spout-fluid.toml) kills the server
after a flushed partial cycle and checks the timer and tank before ticking
again. Like the release, the saved timer is not a serialized recipe: an
eligible machine can reselect its recipe after load. This is not atomic
commit coverage for the world block and the tank.

An unreadable tank is not an empty tank. The [refusal and repair case](../../tests/scenarios/cmr-block-spout-refusal.txt)
keeps malformed, oversized and ambiguous saves intact. A partial debit
changes only the fluid amount and maintains its numeric width, including
on legacy saves. Exhausting a valid tank removes its fluid entry.

The [recipe](https://github.com/iglee42/create-more-recipes/blob/79cc098ec7cf7e457c9c1433c8543d76c9355010/src/main/java/fr/iglee42/cmr/recipes/BlockSpoutingRecipe.java#L30-L78)
uses one block ingredient and one sized fluid. The first block result
transforms the work cell; remaining rolls produce items. For sized fluids,
the spout accepts `fluid_stack` / `fluid_tag` and `neoforge:single` /
`neoforge:tag`, not arbitrary fluid predicates. It shares flat and wrapped
result decoding with CMR fan processing. Before matching a spout recipe, the host must
accept every result stack and return its requested components. A malformed
component or count cannot be discarded to make a cheaper valid recipe.

The work block is tested as its default registered item stack, as in
`BlockSpoutingRecipe.testBlock`. The spout can use the supported composite
item predicates described below, separately from its sized fluid. It does
not read a block entity's payload as item data. The result is cached per
recipe resource generation. The [default-input fixture](../../tests/fixtures/cmr-block-spout-default-inputs.toml)
covers a typed item-first recipe, matching default components, a default
excluded by a fluid-first recipe, a missing component and an unknown guard,
with exact state and fluid checks across a saved restart.

The [synthetic result fixture](../../tests/fixtures/cmr-block-spout-results.toml)
uses a local datapack, not an additional shipped recipe. It tests two
component-bearing byproducts across a saved checkpoint and final restart,
an underfilled tank and five unsupported or malformed recipe controls.
These checks do not claim atomic world edits, tank debits and item drops.

Block Spout transforms the current work cell using
[Create 6.0.7's property-copy rule](https://github.com/Creators-of-Create/Create/blob/mc1.21.1-6.0.7/src/main/java/com/simibubi/create/foundation/utility/BlockHelper.java).
For different blocks, the Rust port copies a supported boolean or common
enum property only when both blocks expose the same value domain. It
round-trips the full result state, retaining defaults for destination-only
or unclassified fields. A six-way facing is not a horizontal facing,
even if both permit the source's direction.

The [shared properties](../../tests/fixtures/cmr-block-spout-properties.toml)
and [different domains](../../tests/fixtures/cmr-block-spout-property-domains.toml)
fixtures check the exact block state, tank debit and underfilled control
across a saved forced stop and another restart. These are synthetic
recipes and use no mod assets.

[CustomFanRecipe](https://github.com/iglee42/create-more-recipes/blob/79cc098ec7cf7e457c9c1433c8543d76c9355010/src/main/java/fr/iglee42/cmr/recipes/CustomFanRecipe.java#L25-L53)
tests the input stack separately from its block or fluid catalyst.
For [NeoForge component ingredients](https://github.com/neoforged/NeoForge/blob/1.21.1/src/main/java/net/neoforged/neoforge/common/crafting/DataComponentIngredient.java#L37-L67),
strict matching compares the full effective component set, not the count.
Partial matching permits other components, but each specified value must
match in full. The port accepts item IDs or a tag and component values it
can round-trip through the stack API. Unsupported predicates are excluded
before claiming a catalyst, rather than silently reduced to an item ID.

The release delegates to NeoForge's 1.21.1 item-ingredient codec. Fan inputs
support [unions](https://github.com/neoforged/NeoForge/blob/2ffbdab6d4ef41bce895fbeb14cca0795af239f0/src/main/java/net/neoforged/neoforge/common/crafting/CompoundIngredient.java),
[intersections](https://github.com/neoforged/NeoForge/blob/2ffbdab6d4ef41bce895fbeb14cca0795af239f0/src/main/java/net/neoforged/neoforge/common/crafting/IntersectionIngredient.java)
and [set difference](https://github.com/neoforged/NeoForge/blob/2ffbdab6d4ef41bce895fbeb14cca0795af239f0/src/main/java/net/neoforged/neoforge/common/crafting/DifferenceIngredient.java)
composed from item, tag and supported component predicates. This covers
named compounds and the vanilla-style list form. A missing tag or unknown
child rejects the recipe; a defined empty tag contributes no items. The
compiler bounds nested expressions and item expansion before registration.
The [compound controls](../../tests/fixtures/cmr-fan-composite-inputs.toml)
exercise a strict union, component-dependent intersection, exclusion and
an unsupported negative child. These local recipes are test fixtures, not
extra shipped recipes or support for every NeoForge codec.

The [synthetic fan recipe controls](../../tests/fixtures/cmr-fan-predicates.toml)
drive six Survival depots. An unknown predicate must yield to ordinary
haunting. Wrong markers, extra strict components and an extra field within
a partial component must keep the original inputs. Positive controls count
the output per input. The server is killed after saving and before pickup;
this checks saved ownership and a later restart, not an atomic transfer.
