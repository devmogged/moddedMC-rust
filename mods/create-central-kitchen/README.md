# Create: Central Kitchen 2.6.2b

Source basis: **Create: Central Kitchen 2.6.2b**, NeoForge Minecraft 1.21.1 by DragonsPlus, released under LGPL-3.0-or-later. The complete original license text is copied to `LICENSE.md`. Reference: `D:/mc-ref/central-kitchen-latest/src/main/java/plus/dragons/createcentralkitchen/common/packager/RecipeUnpacking.java` and compiled methods in the published `create-central-kitchen__2.6.2b.jar`.

The independent `src/recipe_unpacking.rs` ports the full planning order for packages and 1–9-slot inventory layouts:

- Combine equal item/component identities safely, reject overflowing packages and invalid inventory windows.
- Apply package-order crafting layouts when valid, then match occupied storage slots with consistent servings.
- Preserve the one-item-per-slot package layout before attempting bulk batching.
- Match overlapping ingredient choices via source-style subset-memoized backtracking (maximum 512 masks for nine slots).
- Reject a recipe or a full slot without trying an alternative that would violate source order.
- Snapshot every slot; simulate all insertions before any real slot is written; reject stale snapshots and incomplete simulated inserts.

`ItemHandler` mirrors NeoForge's required item handler operations. Callers supply canonical item components and the already-resolved `Ingredient::test` match sets. A runtime mod must obtain those from actual recipe and inventory APIs; arbitrary component-sensitive predicate behavior, recipe reload timing, and NeoForge handler side effects are **not** exercised by the pure Rust tests.

Verification:

```powershell
cargo fmt --package create-central-kitchen -- --check
cargo test -p create-central-kitchen
cargo clippy -p create-central-kitchen --all-targets -- -D warnings
```

Build the native package with `scripts/pack-mod.ps1 -Crate create-central-kitchen` and install it alongside the Create and Farmer's Delight packages. Packagers deliver ingredients to the Cooking Pot's six ingredient slots. Mechanical Arms handle Cutting Boards, Stoves, Skillets, Cooking Pots, pies and feasts; Cutting Boards retain exact stack components and reject deposits while displaying a carved tool. Cutting recipes can be used by Deployers and Mechanical Saws. Saws return bark and straw from applicable stripping recipes. Blaze Burners supply direct or conducted heat and accelerate active cooking. Survival, restart and real-client evidence for these mechanics and the release presentation controls is recorded in [#2102](https://github.com/devmogged/moddedMC-rust/issues/2102).

## Recipe switches

The server reads these Farmer's Delight integration options from
`config/create-central-kitchen/common.json` at startup. Each defaults to `true`.

```json
{
  "recipes": {
    "addTreeBarkToSawingRecipes": true,
    "convertCuttingBoardRecipesToSawingRecipes": true,
    "convertCuttingBoardRecipesToDeployingRecipes": true
  }
}
```

Set `addTreeBarkToSawingRecipes` to `false` to keep stripping wood and bamboo
without returning bark or straw.

## Client presentation

The released `renderDeployerUsingItemWithCustomTransform` option defaults to
enabled. To use Create's ordinary held-item pose, put the following in the
companion client's `config/create_central_kitchen-client.properties` before
starting Minecraft:

```properties
render_deployer_using_item_with_custom_transform=false
```

This preference changes only the local rendering of eligible deployer tools.
It does not change the server inventory, item components or processing.

## Ponder guides

With the companion installed, hold W over the Cutting Board, Cooking Pot,
Stove, Skillet or a supported pie or feast in the inventory. The five release
storyboards demonstrate arm transfers, food portioning, cutting, heat sources
and automated cooking logistics. Press T in a tagged scene to browse related
guides, including the Feasts and Pies group and High Logistics category.
JEI is not included in the BUJA distribution. The scene assets come from the
locally supplied release JARs; original asset binaries are not bundled.

## Release acceptance

All ten scoped acceptance rows in [#2102](https://github.com/devmogged/moddedMC-rust/issues/2102) are on main, including the guide implementation in #2981. The final integrated candidate passed all ten native Survival scenarios, 247 Central Kitchen guide client steps, and 306 Createaddition regression client steps. [Exact artifact, report and screenshot evidence](https://github.com/devmogged/moddedMC-rust/issues/2102#issuecomment-7583803606). Optional food add-ons and JEI are outside the BUJA dependency set.
