# Quark post/furnace recipe advancement readiness

**Authored, unrun, future isolated acceptance only.** This adds no Rust
product changes, resources or alteration to the existing wood-building
disabled, parent-disabled, wood-multipart and variant-furnace scenes.
All thirty exact released recipe JSONs and all thirty matching
advancement JSONs are unchanged; the product removes only the
advancements that follow the existing disabled-module or woodset route.
Two additional pre-existing utility minecart resources are independent
unchanged controls.

Use three independent fresh worlds/configurations, each retained
through two normal boots/stops:

| Arm | Posts | Ancient | Azalea | Blossom | Variant furnaces | Utility minecart recipes |
| --- | --- | --- | --- | --- | --- | --- |
| enabled | yes | yes | yes | yes | yes | yes |
| disabled | no | yes | yes | yes | no | yes |
| selective | yes | no | yes | no | yes | no |

There are 22 vanilla post advancements (11 woods, plain and stripped),
six custom-woodset post advancements (two each ancient, azalea,
blossom; require both flags), and two direct furnace advancements.
Every boot checks exact registrations of all thirty selected
logical blocks: posts each 4,374 states from current wooden_posts.rs
e8aeb538 lines140–162 (3 axes × 3^6 connections × 2 wet states);
Blackstone Furnace 16 and Deepslate Furnace 8 from current
variant_furnaces.rs f312f559 lines35–61 (4 facings, two lit states,
Blackstone alone with two soul values). Native host sorts definitions
before logging, and the PowerShell runner consumes matches from the
current boot cursor. Each startup refuses missing-module registrations
before the single order-independent `expect-all` window for all
selected registrations. The supplementary verifier independently
checks exact state counts and the complete selected registration set.

Probe all 30 exact named advancement and recipe IDs in their released
locations, plus the exact two existing dependent IDs with their
historical spelling `blackstone_minecarft_tweaked` and
`deepslate_minecarft_tweaked` (advancement043c805c/6c610d37,
recipe472699fe/82adc971). Both dependent recipes yield vanilla furnace
minecarts, not extra registered blocks, and the independent existing
utility_recipe_flags.rs da3f8793 and utility_items.rs f5e7ea57
gate them on both the Variant Furnaces module and enabled
`enableMinecarts` option. The selective arm keeps both direct furnace
resources available while excluding these two existing utility
controls. Grate is explicitly separately enabled in every arm; its
existing independent named recipe 971c1568 is checked each boot.

For each enabled resource the natural exact advancement selector must
succeed **before** the explicit named recipe command. The positive
player is never granted that advancement by command. Current pinned
d06740eb player.rs768950dd line5134 dispatches minecraft:tick at its
ordinary twenty-tick cadence, trigger.rs1994c4eb line1256 invokes
the criterion event, and selector parser option.rs b9427df9 L425–451
and predicate mod.rs6bf0e986 L585–600 resolve the exact full ID
and completion state. The existing gold-bars scene f51d4200 uses
the same selector. A disabled recipe/advancement needs its exact
named unknown response, not an error for a similar name. The d067
resource_key.rs ced40ed5 and recipe.rs69a7014f use full-ID lookups;
EnUs b643e43f supplies the exact messages. The recipe command
counts exact matching display IDs, not only new unlocks.
Current old wood-building-disabled0d3be5cb and
wood-building-parent-disabled7ea9fc92 already supply separate
module/item/recipe refusal scenes; old wood-multipart2d3566a0
and variant-furnaces87173a06 cover placement and smelting separately.

The cold boot re-observes availability and the natural completion
selector under the same configuration. A natural tick may re-award
the advancement; this is **not** proof that completion persisted
without re-award. No item grant, payment, placement, crafting,
furnace/timing, interaction, stripping, physical behavior, item
custody, GUI or full Quark parity is claimed or tested. No actual
resource load has occurred here.

Future qualification requires the exact candidate checkout and
d06740eb engine, a compatible known local offline host/bot/Quark
package and safe isolated environment. Do not acquire original media
or use a user world. Use three distinct absent owned run paths and
actually free local ports (examples only):

```powershell
./scripts/scenario.ps1 -Scenario tests/scenarios/quark-post-furnace-advancement-gates-enabled.txt -RunDir run/quark-post-furnace-enabled -Fresh -Keep -FailFast -NoCache -PackagedAssetsOnly -RequiredMmcCount 1 -Port 25565 -Seed 12345
./scripts/scenario.ps1 -Scenario tests/scenarios/quark-post-furnace-advancement-gates-disabled.txt -RunDir run/quark-post-furnace-disabled -Fresh -Keep -FailFast -NoCache -PackagedAssetsOnly -RequiredMmcCount 1 -Port 25568 -Seed 12345
./scripts/scenario.ps1 -Scenario tests/scenarios/quark-post-furnace-advancement-gates-selective.txt -RunDir run/quark-post-furnace-selective -Fresh -Keep -FailFast -NoCache -PackagedAssetsOnly -RequiredMmcCount 1 -Port 25571 -Seed 12345
python tests/fixtures/quark-post-furnace-advancement-gates/verify.py run/quark-post-furnace-enabled run/quark-post-furnace-disabled run/quark-post-furnace-selective
```

Require all three independent actual scenario PASS results, all six
successful normal starts/stops, actual conditioned natural markers,
exact independently identified matched host/bot/package, retained
full logs and configuration. The supplementary checker binds the
per-boot hashes to the retained regular quark.mmc and the same bytes
across three distinct runs, permits only the ordinary nonreparse
host-created `.cache` directory as an extra direct mods entry (no
traversal), and verifies exact ordered named result windows, all
registration sets, save receipts, normal stops and whole-log storage/
panic/registration/bot failure guards including terminal tail.
Synthetic tests check the inert receipt logic and exact authored
commands; they never establish actual startup, advancement or native
gameplay. Keep the draft held until corresponding matched validation.
