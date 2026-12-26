# Farmer's Delight 1.21.1-1.3.4

## Verify the pie artwork in a normal build

The sixteen whole and sliced pie models use two bundled textures. Build the mod
normally; no upstream JAR, asset overlay, or download is required for these
files. Verify both the archive and the ZIP downloaded from an isolated server:

```powershell
pwsh -File scripts/pack-mod.ps1 -Crate farmersdelight -OutDir cache/fd-pack
python -B mods/farmersdelight/stage_release_assets.py --verify cache/fd-pack/farmersdelight.mmc
# Replace the example with the exact ZIP delivered to the client:
python -B mods/farmersdelight/stage_release_assets.py --verify 'cache/resource-pack-<hash>.zip'
```

Each check requires all sixteen model references and the exact pixel files. The
native archive must contain the root `LICENSE.md`; the client ZIP must contain
those notice bytes under `assets/farmersdelight/moddedmc/notices/`. This is not
itself a rendering test. The Linux or Windows real-client pie scenario verifies
what the player actually sees.

**Source and credit.** The [original Farmer’s Delight assets](https://github.com/vectorwing/FarmersDelight/tree/dd8b9b0bfec916a2da88a6d64e3a37f4a02c3259/src/main/resources/assets/farmersdelight/textures/block)
are licensed under the [included MIT notice](LICENSE.md), copyright 2020
vectorwing. Both PNGs are unmodified and match the corresponding files in the
[pinned NeoForge 1.21.1–1.3.4 release](https://modrinth.com/mod/farmers-delight/version/XTVZDOol):

| File | SHA-256 |
| --- | --- |
| `pie_side.png` | `0f88aa89c706e035d94ff18dc9cb8ce3a97907f9989465930151c1bccb9f1f07` |
| `pie_bottom.png` | `e078e3c2949f8e79d00f1bdc3f209c84b8a699bc5b7dc4a5419f2c76e025606d` |

For an independent comparison, pass your pinned local JAR before `--verify`.
The older `--out` option stages only missing files and produces an empty overlay
when both are already bundled. Keep the JAR, generated ZIP and native binary
out of Git. Run `python -B mods/farmersdelight/tests/test_pie_assets.py` for
offline regressions.

## Focused gameplay checks

Run these stock-server scenarios with one freshly packed Farmer's Delight mod.
The two mining scenarios check different things, so a headless pass does not replace the client pass.
The older draft's automatically discovered pot and landing client scenes have
been superseded by the reviewed opt-in fixtures below (#5087 and #5082); use
their adjacent instructions and raw-report checkers. The adopted engine pin
now includes #606, but artifact identity and actual real-client acceptance are
still required. The prior Linux and Windows results are historical receipts,
not tests of this reconciled branch.

| Scenario | What it verifies |
| --- | --- |
| `tests/scenarios/farmersdelight-bale-orientations.txt` | Paid Survival placement against all six faces, rice facing and straw axis, then the same twelve blocks after restart. |
| `tests/scenarios/farmersdelight-cooking-pot-mining.txt` | Aborting a pot break leaves it intact. Bare-hand dry mining and waterlogged pickaxe mining each return one pot; the wet block restores source water and the marked tool loses one durability. |
| `tests/fixtures/farmersdelight-cooking-pot-mining/scenario.txt` (opt-in) | A real client targets dry and wet pots; checks mining progress, sounds and drops against a vanilla string control. |
| `tests/fixtures/farmersdelight-safety-net-landing/scenario.txt` (opt-in) | Compares three equal-distance Survival drops: ordinary slab, upright net, and crouched net. A client-only observer records the fall and 28 ticks after landing, while the server independently records health. |

The last two need the matching Companion and client-testkit; use the existing isolated
`scripts/client.ps1` or Linux graphical harness. A cache or pack inspection is not these tests.

## Compare placed blocks with release strength overrides

In 1.21.1-1.3.4 the rope post, rope gate, cutting board, organic compost and
rice stalk each set hardness and blast resistance with one float. Check
the packaged blocks against those factories using the exact Farmer's Delight 1.3.4 release JAR,
a JDK 25+ and a directory with matching `pack-dev` and `moddedmc-bot` binaries:

```powershell
$jar = 'cache/FarmersDelight-1.21.1-1.3.4.jar'
python -B scripts/port_batch.py $jar --port-dir mods/farmersdelight `
  --verify-blocks cache/fd-pack --factory-strength --bin-dir engine/target/pack --port-number 28644 `
  --select farmersdelight:rope_fence --select farmersdelight:rope_fence_gate `
  --select farmersdelight:cutting_board --select farmersdelight:organic_compost --select farmersdelight:rice
```

Omit all `--select` arguments to include every supported block. The extra
checks compare only the literal `strength(F)` or `strength(FF)` input to a
single placed state. They do not infer a block item, light, mining tags or
gameplay. A missing or different block fails the probe; for example, the
Cooking Pot should measure 0.5 / 6, not its carrier's 2 / 2.

Inspect `results.json` in the printed trial directory. Each extra row has
`factory_strength` provenance and remains in `review` even on a match.
`factory_strength_review` explains unresolved declarations. Ordinary
`--verify-blocks` checks and generated source are unchanged.

## Check whether a placed plant can be overwritten

The release copies tall grass but overrides `canBeReplaced`. An ordinary
strength check cannot see the difference. This read-only probe compares a
literal Java decision with the **native replaceable flag**. Use the pinned
JAR and trusted package above on a free local port:

```powershell
python -B scripts/port_placement_probe.py $jar --port-dir mods/farmersdelight `
  --verify-placement cache/fd-pack --bin-dir engine/target/pack --port-number 28644 `
  --state 'farmersdelight:wild_rice[half=lower,waterlogged=true]' `
  --state 'farmersdelight:wild_rice[half=upper,waterlogged=false]' `
  --state 'farmersdelight:wild_rice[half=lower,waterlogged=false]' `
  --state 'farmersdelight:wild_rice[half=upper,waterlogged=true]'
```

Repeat `--state` for each full selector in registration order. A bare ID
checks only the default state. With no selectors, the probe checks the
defaults of all supported declarations. It accepts only direct vanilla
copies with a constant instance method on the concrete class. Dynamic
decisions such as rope placement stay in review. A difference, unresolved
selector or unreadable result fails the comparison. The probe does not
generate a block or certify placement behavior. Run `farmersdelight-wild-crops`
for the actual Survival uses and `farmersdelight-wild-rice-neighbors` for
source-water restoration, support and loot.

To review the wild crops, omit the rice-only selectors. For direct
`FlowerBlock` subclasses that forward the same holder, integer duration
(converted to float) and copied settings, the report includes
`flower_constructor`. It records the literal `MobEffects` field and
constructor argument, **not** a registry ID, a tick count or proof of
crafting. Check those against the source Minecraft version. The six
1.3.4 rows match the release's `minecraft:small_flowers` item additions;
wild rice isn't one of them.

## Check what villagers pick up and eat

`CommonSetup.registerItemSetAdditions` changes two different 1.21.1 tables.
For an offline review of that exact release, use:

```powershell
python -B mods/farmersdelight/verify_villager_diet.py $jar
```

A number under `nutrition` is the villager food value, not player hunger.
`null` means pickup only, e.g. a rice panicle. This mod-local reader
requires the pinned JAR, verifies the two literal collection updates and
resolves the suppliers against the item registry. It neither executes the
JAR nor infers the results of arbitrary setup code.

To compare all seven registrations, pickup memberships and effective
food components with a trusted package, reuse the isolated item probe:

```powershell
python -B mods/farmersdelight/verify_villager_diet.py $jar `
  --verify-items cache/fd-pack --bin-dir engine/target/pack --port-number 28644
```

This checks the effective `minecraft:villager_picks_up` tag and
`minecraft:villager_food` component (including its absence), not whether
the AI picked an item up, bred or planted a crop.

## Exercise chance cutting recipes without changing the ordinary board gate

Use the pinned release as the provider. The ordinary `--board` check still skips
random outputs. To test those recipes separately, give the tool Fortune I and
set the per-level bonus to its upper bound in the local test world:

```powershell
python -B scripts/port_board_fortune.py $jar `
  --ingredient minecraft:axes=minecraft:iron_axe `
  --ingredient minecraft:hoes=minecraft:iron_hoe `
  --ingredient minecraft:pickaxes=minecraft:iron_pickaxe `
  --ingredient minecraft:shovels=minecraft:iron_shovel `
  --out cache/fd-review/fortune.txt
./scripts/scenario.ps1 -Scenario cache/fd-review/fortune.txt `
  -ModsDirectory cache/fd-pack -RunDir run/fd-fortune -NoCache
```

Choose a fresh output file and use a trusted locally built package. The
scenario installs the existing test fixture in that run only. It checks the
enchantment, rejected tool, input debit, tool damage, each landed stack and
the player's exact pickup counts. The JSON report retains the real chances;
the projection affects only expected quantities, not recipe files or the mod.
To review an add-on, also provide `--addon path/to/release.jar --package name`
and stage its package beside Farmer's Delight. The helper rejects duplicate
example input/tool pairs, including against the provider. It excludes
conditional recipes and doesn't measure normal odds or cover every tag member.
