# Farmer's Delight 1.21.1-1.3.4

## Include the pie artwork in a local build

The sixteen whole and sliced pie models share two textures that are not in the
source tree. A server-only build still loads, but the host substitutes its
placeholder on the sides and bottoms. Start from the repository root with the
[pinned release](https://modrinth.com/mod/farmers-delight/version/XTVZDOol)
in the ignored `cache/` directory. The helper verifies `module-lock.json` and
accepts only the two missing dependencies traced by the shared art importer.
See the port's [MIT notice](LICENSE.md).

```powershell
$jar = 'cache/FarmersDelight-1.21.1-1.3.4.jar'
python -B mods/farmersdelight/stage_release_assets.py $jar --preflight
python -B mods/farmersdelight/stage_release_assets.py $jar --out cache/fd-pies.zip
pwsh -File scripts/pack-mod.ps1 -Crate farmersdelight -AssetPack cache/fd-pies.zip -OutDir cache/fd-pack
python -B mods/farmersdelight/stage_release_assets.py $jar --verify cache/fd-pack/farmersdelight.mmc
```

`--preflight` verifies the declared archive digest and checks both required ZIP
members without staging or searching for substitutes. A missing member fails
with its exact path. This remains opt-in; ordinary preview builds are unchanged.

Choose a new ZIP name for a new run. Do not commit the local JAR, ZIP or package.
After starting an isolated server with that package, run the same `--verify`
command against its actual `cache/moddedmc/resource-pack-<hash>.zip`. This
checks the sixteen model references, both texture files and the original notice.
The native `.mmc` must have an exact root `LICENSE.md`; the served `.zip`
must carry those same bytes under `assets/farmersdelight/moddedmc/notices/`.
The verifier accepts a numbered license when an earlier slot contains other
credits, but not a notice belonging to another mod. Use the source notice
from the checkout that built the package. This does not replace a visual check.

Run `python -B mods/farmersdelight/tests/test_pie_assets.py` for the
offline checks, including input/staging agreement and fallback rejection. The
ordinary CI Scripts discovery is limited to `scripts/test_port_*.py`, so run
this explicit command for release verification. No downloaded assets are needed.

## Compare placed blocks with release strength overrides

In 1.21.1-1.3.4 the rope post, rope gate, cutting board, organic compost and
rice stalk each set hardness and blast resistance with one float. Check
the packaged blocks against those factories using the same JAR as above,
a JDK 25+ and a directory with matching `pack-dev` and `moddedmc-bot` binaries:

```powershell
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
