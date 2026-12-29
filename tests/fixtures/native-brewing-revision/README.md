# Native brewing availability across recipe revisions (Refs mmc-engine #616)

**Test readiness only.** This fixture is not part of automatic scenario discovery.
No actual gameplay, app engine pin or performance qualification is claimed.
The merged [mmc-engine #616](https://github.com/devmogged/mmc-engine/pull/616)
is present in engine integration commit
`3e6200389c376cad8a088232e4e115957aa5f4a6`; the app's current production
pin at the time of authoring is still `876ed03cefe10107e595fd8aafaf137ba7d39b6f`.
The separate recipe-book packet/cache revision witness belongs to the #4781
scope. This one is only native brewing lookup and physical slot admission.

The existing `survival-brewing-stand-native.txt` exercises the built-in path.
The current engine's `stock_registered_and_dynamic_brews_have_ordered_exact_winners`
unit test checks resolver priority. Neither independently establishes changing
dynamic recipe availability in a warm world or subsequent cold restore.

## Fixture design

A single synthetic datapack with exactly two brewing recipes and one independent
crafting sentinel is installed before boot. No original resources or mods are
used. The `minecraft:brewing` rows use the actual native parser's input/item,
optional input potion, reagent/item and output/components forms. Paper is outside
the built-in potion-item set; paper, cobblestone and quartz do not occur in the
pinned generated stock brewing table. Three separate physical stands and four
hoppers in one loaded chunk are deliberately never replaced after initial setup.

- **A** (1028,300,1028): offer one paper through the west-facing neighbor hopper
  and one cobblestone through the top hopper. Disable the fresh pack and require
  both exact offers to remain, the native stand empty and its fuel loaded but
  unspent. After enabling the same pack without touching either offer, require
  actual hopper debit, two exact admitted items, the active countdown, one
  water potion result, one consumed reagent, and the unchanged remaining fuel
  through completion. The paper and cobblestone were not put into the stand by
  a console item command.
- **B** (1032,300,1028): an explicit water recipe matching only water, not an
  adjacent Awkward potion. Both actual bottles share one stand and the physical
  top hopper supplies one quartz. Require both bottles in the original slots,
  a real active brew, the exact single splash-Awkward result, the original
  wrong-potion bottle unchanged, an empty reagent slot and no extra result.
- Keep both stands warm. Administratively remove the previously witnessed A
  output, stage a second physical offer and require another real active
  countdown. Disable the pack while this batch is still active; require its
  actual paper and cobblestone untouched, timer zero and the original fuel
  already spent at brew start (no refund claim). Independently replace B's
  already witnessed result with a new water input, leave the other bottle and
  empty third slot, then offer fresh quartz and paper from its two hoppers
  while disabled. Both offers must remain in their actual source inventories.
- **S** (1036,300,1028): an independent ordinary water/nether wart brew, then
  ordinary Awkward/magma cream and, after cold restart, Fire Resistance/redstone.
  These three exact stock results, reagent debits and fuel values prove
  continued legitimate ticking and the unchanged stock recipe path in the
  same worlds. Ingredients are ordinary virtual game items only; no drink,
  player custody or graphical pose is tested.

The same saved A and B stands and their exact inventory state are read before any
new cold-boot offer. The disabled selection is witnessed by the same scoped
sentinel and the actual two stands' refusals. After another measured stock
brew, the cancelled batch and both still-unpaid offers must remain unchanged.
Every sprint has independent start/end Overworld game-time replies. The
scenario uses fixed actual seed 12345, loaded cell checks and a live spectator
bot for sprint reports; the bot does not edit an inventory.

The explicit administrative setup/reset commands are fixture staging, not
Survival acquisition. No broad recipe-owner, arbitrary custom component,
unrelated inventory, latency, GUI or cross-version parity claim. A failed
native condition is a failed result, not a reason to loosen a matcher.

## Later qualified execution (not authorized by this fixture)

Only after a separately qualified and explicitly approved current app/engine
pin includes #616, use the exact matching stock pack-dev and moddedmc-bot binaries
in a new isolated clean checkout/run. Verify their build identities, actual
app/engine commit, locks/toolchain, and all fixture/datapack bytes. Keep the
old #4896 and other performance holds separate; this is not a pin/benchmark
admission gate or a way to retry those results.

The ordinary runner's `-PackagedAssetsOnly` mode currently requires a positive
`-RequiredMmcCount`. This intentionally zero-mod fixture must use a new absent
relative RunDir, no `mods` directive, no `-ModsDirectory` or `-Vanilla`, and
`-NoCache -FailFast -Keep`. Do not reuse an existing run or add a dummy package
to obtain the packaged-mode receipt. Use a clean private checkout without asset
fallback archives or inherited JAR paths, enable the host's already-existing
`MODDEDMC_PACKAGED_ASSETS_ONLY=1` refusal mode in the isolated child environment
and preserve INFO logging. Record the empty mod staging and resulting direct
directory entries separately, plus native binary and fixture hashes. No
original asset lookup is needed. An illustrative, future authorized invocation
from the repository root (replace the placeholders with the exact owned
paths; do not run now):

```sh
pwsh -NoProfile -File scripts/scenario.ps1 \
  -Scenario tests/fixtures/native-brewing-revision/scenario.txt \
  -RunDir run/native-brewing-revision-fresh-id -Port 31981 \
  -Seed 12345 -ViewDistance 3 -SimulationDistance 3 \
  -Exe /qualified/stock/pack-dev -BotExe /qualified/stock/moddedmc-bot \
  -NoCache -FailFast -Keep
```

Capture the *complete* ordinary runner console, its exit status and the
unchanged retained `scenario.log`. Preserve the actual copied datapack hashes
and effective zero-mod inventory; the checker does not attest those sources
or launch anything. Then verify the exact same run's receipts:

```sh
python scripts/check_native_brewing_revision.py /owned/run/transcript.txt \
  run/native-brewing-revision-fresh-id/scenario.log
```

The bounded reader requires all literal scenario steps and each actual
command-owned acknowledgement in their original order, with two complete
native readiness/normal-stop ranges. The console's accepted lines must match
the retained raw log in the same boot and order. Unique named phase receipts,
exact sprint/game-time deltas, the independent full-log rejection, successful
normal exit and absence of mod or local-asset admissions/failures are
mandatory. Raw log SHA-256 is reported, not a third-party attestation. The
ordinary synthetic Python tests check source shape and deliberate parser
failure controls; they never start a server, package a mod, or run the scene.
