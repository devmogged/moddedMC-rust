# Create: Copper and Zinc 2.0.0

This drop-in recipe port targets Create 6.0.10. It supplies the six Asurine and
Veridium mixing, crushing, and milling recipes from the pinned 2.0.0 release.
Create already provides the processing mechanics; this mod adds recipe data only.

The reference artifact is the official Modrinth NeoForge 1.21.1 file
create_copper_and_zinc-2.0.0-neoforge-1.21.1.jar (version 1Z1LCW5Z). Its
SHA-512 is recorded on issue #1209. No upstream code, textures, or other assets
are included.

Acceptance: the three `tests/scenarios/create-copper-zinc-*.txt` scenarios
passed on the freshly built server with both material variants and restart
persistence. Mixing consumed 250 mB of water and 50 mB of lava respectively.
The isolated 26.3 client passed `tests/client/create-copper-zinc-materials.txt`;
the rendered models resolved to `create:block/asurine_natural_0` and
`create:block/veridium_natural_0`, and the captured screenshot was inspected.
Artifact hashes and report paths are recorded on #1209 and #1248.
