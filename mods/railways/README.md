# Steam 'n' Rails

This port follows Forge 1.7.3 for Minecraft 1.20.1, built from release revision
`e5947616ee54cabea325ea61ce2e9be107f61225`. The Rust mod uses Create's
standard track placement and railway graph through `create:tracks` v1.
[Released JAR](https://modrinth.com/version/7Uk6lWkU) ? [Release source](https://github.com/Layers-of-Railways/Railway/tree/e5947616ee54cabea325ea61ce2e9be107f61225)

Build with `scripts\pack-mod.ps1 -Crate railways -Dependencies create` and
install alongside `create.mmc`. Supply the released JAR locally through
`MODDEDMC_ASSET_JARS` for the oak track models.

Ordinary standard-gauge tracks can share a route with Create andesite track.
Apply two nuggets with a Deployer, then finish the selected sleeper with a
Mechanical Press. Crimson, warped and blackstone tracks use gold nuggets.
The other ordinary materials use iron or zinc. Bamboo track starts with a
piece of bamboo, and stripped bamboo track starts with a bamboo slab.
