# Create More Recipes for moddedMC

Partial native Rust port of Create More Recipes `1.2.1-fix1` (NeoForge 1.21.1), built as the separate `create-more-recipes.mmc` binary. Original project by iglee42, MIT licensed.

## What currently works

- `cmr:snowman_cooler`: all 16 facing/heat states, player item fueling, regular and special cooling, creative fuel logic, and the fuel timer saved as original Java NBT (`fuelLevel`, `burnTimeRemaining`, `isCreative`). Existing `Goggles` and `TrainHat` NBT fields survive loading and saving.
- Regular fuel via source-defined item tags: snow block, snowball, packed ice, blue ice, powder-snow bucket. Powder snow returns its empty bucket.
- `cmr:frozen_cake` special fuel, and the `cmr:frozen_cake_base` item registered separately.
- `cmr:empty_snowman_cooler`, its original recipe, block loot for both coolers, and their mineable pickaxe tag. The original empty cooler loot table drops a filled cooler. Capturing a tagged spawner, thrown-snowball fuel, goggles, and Mechanical Arm fueling are supported.
- `cmr:block_spout`: a 1000 mB tank connected to Create pipes, comparator output, released block-spouting recipe and restart persistence. The dirt-to-grass recipe consumes 500 mB water. Create also accepts the released cooled/frozen heat requirements for basin processing.
- Custom fan recipe implementation: datapack `cmr:custom_fan` recipes, block and liquid catalysts, item/fluid tags, chance outputs, and Create's shared airflow/transport timers. The release contains no built-in custom fan recipes.

Build and pack on Windows from the repo root:

```powershell
powershell -NoProfile -File scripts/pack-mod.ps1 -Crate create-more-recipes -Dependencies create
```

Install both `create.mmc` and `create-more-recipes.mmc` in the server's `mods/`. The package includes the released MIT-licensed assets and data; see `THIRD-PARTY-NOTICES.md`. Actual companion-client rendering still needs verification.

For custom fan recipes, pack with `-Dependencies create` and install Create as well. `tests/scenarios/cmr-custom-fan.txt` covers loose items, depots, belts, priority, the liquid/waterlogged distinction and component-bearing results retained after restart. Arbitrary NeoForge ingredient codecs still require a native equivalent.

Run unit tests and checks:

```powershell
cargo test -p create-more-recipes
cargo fmt --package create-more-recipes -- --check
cargo clippy -p create-more-recipes --all-targets -- -D warnings
```

Run `tests/scenarios/ws4-cooler.txt` on a WS-4 port using WS-0's shared `pack-dev.exe` and `moddedmc-bot.exe`. It checks block and datapack registration, mineable tags, original empty-cooler loot, regular/special fuel consumption, powder-snow bucket remainder, and the original saved NBT through a restart. A scratch copy of Create's `p1a-create.txt` with both `.mmc` files loaded passed on port `26042`. Logs are in `N:/mmc-coord/notes/WS-4-*.log`.

## Still missing

- Smithing Press: client rendering and a Java oracle run. Recipe assembly, sided slots, whole-stack swaps, the 240-tick cycle, restart, belt/hopper transport and manual ingredient roles are covered by `cmr-smithing-press.txt`, `cmr-smithing-transport.txt` and `cmr-smithing-roles.txt`.
- Moving cooler/conductor behavior, the full renderer, animations and an original 1.21.1 NeoForge differential oracle run. Collision, capture particles and fuel effects have scenarios (`cmr-cooler-collision.txt`, `cmr-cooler-capture-particles.txt`, `cmr-cooler-fuel-effects.txt`) but no real-client comparison yet.

Capturing live snow golems with the empty cooler works through the item-owner living-entity hook (`cmr-cooler-capture-living.txt`), including in creative, as released.
