# Capsid under a furnace

The [1.22.9 Capsid](https://github.com/AlexModGuy/AlexsMobs/blob/4733c6f994a3aaa266168045c3dba7d69018d471/src/main/java/com/github/alexthe666/alexsmobs/tileentity/TileEntityCapsid.java#L74-L121) looks at the inventory **above** it, but queries that inventory's **UP** face. For a furnace this means the input slot, not its fuel or output. It moves the whole stack or leaves the source alone. A regular active Capsid recipe resets the lift instead.

Previously the native implementation ignored a non-Capsid upstairs. A Survival player put two marked raw iron in a Capsid under a blast furnace; after 21 ticks the original native package still had not transferred them. The fix uses the existing sided, ticking-inventory transaction. The Capsid debit and furnace-stack credit are checked and saved together.

[Four live controls](../../../tests/scenarios/alexs-mobs-capsid-furnace-input.txt):

- An empty blast-furnace input gets both marked pieces on tick 21 but nothing on tick 20, even if the furnace turns in between. Its output stays empty.
- A furnace with 63 matching iron refuses a two-iron offer. Both stay below; the furnace stays at 63.
- A smoker with an occupied input refuses a marked piece of coal. It never redirects it into the empty fuel slot.
- Cod stays in the Capsid while its ordinary recipe is active. The furnace gets no cod.

The checks repeat after a second transfer window and after a server restart; no loose items appeared. The new scenario passed 49 checks. The [existing stacked Capsid scenario](../../../tests/scenarios/w1-alexs-mobs-capsid-occupied-lift.txt) passed 46 on the same final package. The first run on an intermediate candidate timed out while placing a fixture item, before any lift; an unchanged rerun and the final-package replay passed. All 54 mod Rust tests passed. Official Linux host/bot from `db18e26a`, engine `e6802932`; native package SHA-256 `fd2d95eedb799d1bfbec391f82d998f1d0a8764d51cbec28f195fba9c7f1d6da`.

This covers the single UP-facing input of ordinary furnaces, smokers and blast furnaces. It does not implement multi-slot credits across a chest, arbitrary Forge handlers, or the separate Ender Eye/rod transformation.
