# Quark Industrial Iron Plate recipe gate readiness

This authored **unrun** fixture supplements the held Industrial
Palette iron plate resource gate. It changes no production code,
released recipe/advancement JSON or existing scenes. Three independent
fresh private worlds are deliberately used: enabled with the plate
option absent (released default), enabled with `enableIronPlates:
false`, and module disabled with that option true. Each independently
copies `vertical-slabs.json` with enabled true; do not switch the
configuration of an already persisted world or registry.

The current product lists exactly 21 existing gated resources: 17
recipe IDs (eight direct shaped, four combined vertical craft/revert,
five direct stonecutting) and four present combined advancement IDs.
The d067 recipe give command checks the actual display-ID stream;
`recipe_book_add.rs` enumerates each dynamic shaped/shapeless/stonecut
recipe once. Each arm probes all 17 named IDs. Default expects a
display receipt for each, plus explicitly grants and checks all four
advancement IDs with the actual full-ID selector. Each off arm requires
all 17 plus four exact unknown responses. Both independently registered
vertical-only cutter IDs are always admitted: they require only
`vertical_slabs`, not `iron_plates`. This is resource/display admission
only, not graphical recipe book, naturally earned advancements or
the eight absent original advancement files.

Native `stone_palette.rs` registers the existing plate blocks,
pillar and slab variants even when the resources are excluded.
`vertical_slabs.rs::register_custom` independently obeys its own enabled
flag. Registration (iron/rusty solid, pillar, iron/rusty vertical slab)
is observed before and after a normal cold boot. Do not infer block
removal or a separate ladder module policy.

The existing quark-industrial-plates scene (efd4cdb2) already exercises
the iron plate ring recipe: eight iron ingots in 1/2/3/4/6/7/8/9,
empty center, and 24 outputs. The new scenes use that actual Survival
crafting-table matrix with input slot checks and output zero shift-click.
Default observes 24 paid plates and zero remaining iron; each off arm
observes empty output before and after attempted transfer, returns eight
ingots and observes zero plates. A deliberate fixture inventory clear
only follows the witnessed craft result.

The distinct stonecutter stage seeds registered iron plate item(s) and
one rusty plate, independent of the gated recipe. The existing
stonecutter-choices scenario (bcb6cc08) uses actual menu slots 29/30 for
hotbar input, the bot's output/count selection from the server's
selectable recipe stream, and output 1 left-click then player slots
2/3/4. In default, plate count two pays one registered iron pillar,
leaving one plate. All arms then pay one plate to two iron vertical
slabs, and one rusty plate to two rusty vertical slabs. No request to an
unavailable bot stonecut action is fabricated: both off arms refuse the
gated stonecutter recipe displays by exact named unknown responses;
the remaining real menu selections are the two preserved vertical-only
recipes. Only the paid direct cut and both preserved cuts are exercised
by these authored plans; no unavailable-option button, broader
stonecutter choice-set, reload or GUI proof is implied.

After the distinct stonecutter stage, raw read-only total item counts and
conditioned native inventory identities observe no remaining raw plate,
one pillar only in default, and two of each vertical slab. The final
world/player inventory is not rebuilt at the next boot: repeat exact
admissions/registrations and same retained counts. Each fresh arm uses
the identical matched package and its own stable two-file config.

## Future verification (authorized isolated matched runtime only)

Prepare the exact current held commit, engine pin, private matching
pack-dev host/bot and Quark package, then use three distinct fresh
owned run directories and actually free game/pack port pairs. An
existing supported disabled-updater/no-outbound environment is
required. No external media, launcher, public tunnels or weakened gates.
With the matching builds already available, from the repository root:

```powershell
./scripts/scenario.ps1 -Scenario tests/scenarios/quark-iron-plate-recipe-default.txt -RunDir run/quark-iron-plate-default-proof -Fresh -Keep -FailFast -NoCache -PackagedAssetsOnly -RequiredMmcCount 1 -Port 25565 -Seed 12345
./scripts/scenario.ps1 -Scenario tests/scenarios/quark-iron-plate-recipe-plate-off.txt -RunDir run/quark-iron-plate-plate-off-proof -Fresh -Keep -FailFast -NoCache -PackagedAssetsOnly -RequiredMmcCount 1 -Port 25568 -Seed 12345
./scripts/scenario.ps1 -Scenario tests/scenarios/quark-iron-plate-recipe-module-off.txt -RunDir run/quark-iron-plate-module-off-proof -Fresh -Keep -FailFast -NoCache -PackagedAssetsOnly -RequiredMmcCount 1 -Port 25571 -Seed 12345
python tests/fixtures/quark-iron-plate-recipe-gates/verify.py run/quark-iron-plate-default-proof run/quark-iron-plate-plate-off-proof run/quark-iron-plate-module-off-proof
```

The sample ports are not reservations. Require all three actual independent
scenario PASS results, normal exits, exact matched host/bot/package identity,
full logs and retained exact config pairs. The independent verifier checks
exact config bytes, each two-boot/save receipt and same-package identity,
registration evidence, exact ordered named unknown response pairs, active
display count and raw ordered item counts. The actual harness additionally
verifies the particular command admission, explicit advancement selector,
conditioned native identities and matrix/paid menu slots. A successful raw
checker alone is not proof of real interactions or process exits.

Synthetic tests only use invented logs, inspect fixture source and never
launch the game. No actual paid/refusal craft, stonecutting, retained
state, recipe-book GUI, natural advancement, original source playthrough,
custody or full module parity is established by authoring this fixture.
The draft remains held for matched actual validation.
