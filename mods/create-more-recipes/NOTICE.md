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
