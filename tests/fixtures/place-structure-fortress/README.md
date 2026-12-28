# Paired Nether fortress command readiness (issue #6)

This is an authored, **unrun**, opt-in stock pair. It stays outside
`tests/harness/` automatic run-all discovery because block parity has
not been qualified. It does not change world generation or the engine.

The historical issue asks for the same `/place structure minecraft:fortress`
at (1074, 64, 258), seed 20261120. The merged #1143 changed command starts
to the world/chunk-seeded generator but explicitly did not qualify Java
block replay. The existing native-only
`tests/client/worldgen-fortress-corridor-stairs.txt` uses this exact
command and the same force-loaded rectangle. Its six known roof, stair
and fence witness positions also appear in the separate
`tests/scenarios/worldgen-fortress-corridor-stairs.txt` natural-generation
fixture. They are historical targets to test, not observations on a new
Minecraft release.

On both fresh stock copies, load the command area and the two observed
corridor chunks. Conditionally preclear only the four matching historical roof/stair
block IDs. Already-air is valid; an unrelated cell is never cleared.
Allow 20 ordinary ticks and require all four cells to be air on both
servers. That bounded control prevents a pre-existing natural fortress
from satisfying the positive command assertions by itself. The actual
command is itself conditional on all three loaded witnesses and all
four air prerequisites, so it cannot run on a failed preclear. Invoke
the real command once at the original position, require its successful
placement acknowledgement and allow 20 ticks for ordinary block updates.
Then require all six known roof/stair/fence block IDs, including the
four previously empty cells. No other blocks are authored as expected
fortress material; the two fence cells are supplementary witnesses.

## Future verification (only on a matched authorized runtime)

Use the currently matched native host, engine gitlink, harness and bot,
and an already provisioned verified Mojang 26.4.1 stock dedicated server.
Fresh isolated world directories, no mod packages, no external media or
asset fetching, ordinary admission gates, no existing saves or profiles.
Record the exact host/reference SHA-256 values, source commit/pin, full
console/assertion report and normal stopped-world receipt. The prior
26.3 result is not a substitute. From the repository root with all
matching builds already available:

```sh
moddedmc-harness run tests/fixtures/place-structure-fortress/probe.txt \
  --reference vanilla:/approved/26.4.1/server.jar --subject /built/pack-dev \
  --bot /built/moddedmc-bot --keep --json
moddedmc-harness compare-blocks \
  <report-directory>/checkpoint-1/reference/world/dimensions/minecraft/the_nether/region \
  <report-directory>/checkpoint-1/subject/world/dimensions/minecraft/the_nether/region \
  1058 55 352 1062 68 361
moddedmc-harness compare-blocks \
  <report-directory>/checkpoint-1/reference/world/dimensions/minecraft/the_nether/region \
  <report-directory>/checkpoint-1/subject/world/dimensions/minecraft/the_nether/region \
  1043 48 362 1052 61 366
```

These two inclusive saved block boxes (700 cells each) are the actual
historical corridor-piece bounds from #1107. The existing comparator
checks coordinate-matching Full chunks and canonical block states,
including properties. A missing/incompatible save or incomplete
command/assertion receipt is unqualified, not air or parity. Do not
substitute an older format or suppress failure to get a result.

Require all paired command assertions and both saved comparisons
without allowances. The boxes are a bounded sample, not the full
fortress, and include other terrain within those bounds. A mismatch
describes observed saved states, not by itself the cause or a structure
placement versus surrounding generation classification. Even zero
differences qualify only the observed 1,400 cells and command witnesses;
other pieces, loot, natural generation and full #6 acceptance may still
need testing. The independent static tests check the exact authored
command scope and old witness anchors without launching either server.
