# Create: New Age

Partial native port of **Create: New Age `1.2.0+mc1.21.1`** (NeoForge), BSD-3-Clause (Antarctic Gardens). Source reference: the exact released jar, not the newer public branch. Supply original release assets locally via `MODDEDMC_ASSET_JARS`; no original game or Create art is bundled. See `docs/ws/create-addons.md` for the release inventory.

## Implementation and evidence

- Merged wiring, reciprocal connections and restart persistence, street-light storage/depletion, passive items/magnets, and connected lamp posts were live verified in the earlier standalone packages (#75, #114). Client rendering and wrench parity still require manual checks.
- The generation branch implements actual Create kinetic consumers and generators, coil/brush energy production, committed electrical delivery, motor tiers and extensions, heat transport, heater/Stirling ticks, reactor fuel acceptance/distribution and vent extraction, corium thermal random ticks, and energiser storage/kinetic consumers. These paths compile and have unit coverage but are **not yet live verified**.
- 33/36 released block IDs and all 18 standalone items are represented; 266 additional states are allocated out of the assigned 400. Registration is not equivalent to full gameplay parity.
- 52/55 recipe files, 33/36 loot tables, 12 tag files and six ore-generation resource files are included. Vanilla crafting files use the native datapack path. Create custom recipes and energising/assembly steps require end-to-end verification. The ore placements omit the unsupported Create-only config filter, following the native zinc convention.

The package depends on `create`. Use the repository packer with `-Crate create-new-age -Dependencies create`, the active shared build gate, pack profile and isolated target. Settings load once at startup from `config/create-new-age/server.toml`, seeded from `server-defaults.toml`. Implemented settings cover wire limits, conductivity, network depth, street-light storage, coil/motor and thermal/reactor arithmetic. Configuration for missing mechanisms is recorded but does not enable those mechanisms.

## Open parity work

The combined server currently fails before gameplay with `custom block carrier slots exhausted` (issue #72); widening runtime IDs alone does not expand the stock-client carrier pool. Heat pump alone needs 384 states (six directions times six connection bits); full exact registration needs about 652 additional states, beyond the assigned cap of 400. Solar needs raw sky light and world sky darkening. Energising requires a public Create transported-stack processor, hold/pass and atomic whole-stack conversion/assembly integration. Heater-to-boiler integration requires a shared heat-source provider. Nuclear radiation effects, active-rod destruction/explosions, falling corium/resistance behavior, cross-entity crash-atomic transactions, wire rendering, selected-inventory auto-unbinding, scroll controls, and exact models/collision/sounds remain incomplete. Some physical templates and generated coil geometry are approximations. Do not ship this as full parity.

Verification: targeted fmt, strict Clippy and 29 unit tests pass; both optimized packages build. Pending combined live scenarios: `create-new-age-generation`, `create-new-age-motors`, `create-new-age-thermal`, `create-new-age-reactor`, `create-new-age-energiser-storage`, plus earlier wiring/light/lamp/item/magnet regressions. See `docs/CLIENT-CHECKS.md`.
