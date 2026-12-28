# Alex’s Mobs: movement, local snow and the grapple

These four checks cover issue #2670, not the complete mod or its appearance. In the matching Alex’s Mobs 1.22.9 source, look at EntityBananaSlug for contact and climbing, EntityMoose and EntityGrizzlyBear.isSnowingAt for snow, and ItemSquidGrapple.releaseUsing for hand selection.

| Behavior | What the native test distinguishes |
| --- | --- |
| Slug ceiling contact | A real top slab catches a registered slug moving upward. Removing it restores gravity; the same slug lands with its original health. |
| Slug wall climbing | Two falling slugs start with the same velocity. Only the one that physically hits the wall has its fall distance clamped; removing the wall lets its fall distance accumulate again. This checks the engine’s climbing physics, not a rendered pose. |
| Moose snow | At Y=260 in one taiga, the exposed Moose acquires snow and the sheltered one does not. A Survival player can remove the coat with one shovel use. On a cold reload both naturally snowy animals shed snow within the first twelve world steps after returning to the chunk; a coat placed by a Survival player remains. The original stores Snowy and SnowPerm, but never saves snowTimer. |
| Squid grapple | Players put the same grapple in their main hand and offhand. Switching the client’s dominant hand mirrors the hook origin; both players cast toward the same wall and can recall the hook. |

Use the ordinary scenario runner with a matched server, bot and one freshly packed Alex’s Mobs module. The scenarios under `tests/scenarios/` are `alexs-mobs-banana-slug-contact`, `alexs-mobs-banana-slug-wall-physics`, `alexs-mobs-moose-snow`, `alexs-mobs-moose-snow-restart`, `alexs-mobs-squid-grapple` and `alexs-mobs-squid-grapple-left` (all `.txt`). Leave `MODDEDMC_BOT_MAIN_HAND` unset for the default right-handed player and set it to `left` only for the last case. This sends the ordinary Minecraft client settings packet; it is not an operator command that edits the player. The separate stock-client fixture `tests/client/pack/alexs-mobs-squid-grapple-left-client.txt` exercises the actual settings screen.
