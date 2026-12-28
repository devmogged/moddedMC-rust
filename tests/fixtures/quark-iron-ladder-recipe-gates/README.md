# Quark Iron Ladder recipe gate readiness

This authored **unrun** fixture supplements the held Industrial Palette
Iron Ladder resource gate. Production code, released recipe and
advancement, and prior source/ordinary evidence are unchanged. Three
independent fresh private worlds are deliberately used: module enabled
with the ladder option absent (released default), module enabled with
`enableIronLadder: false`, and module disabled with that option true.
Do not switch the configuration of an already persisted world/registry.

The released iron recipe uses the H pattern `N N / NIN / N N` with
six iron nuggets and one iron ingot, producing three ladders. The
packaged nugget and ingot tags contain the corresponding vanilla items.
The exact released advancement is
`quark:recipes/building_blocks/building/crafting/iron_ladder`. The
current recipe give command checks the actual display ID, and the
dynamic advancement parser resolves the exact full ID from the loaded
datapack. In the default case the recipe is admitted and an explicit
grant plus selector verifies the advancement; in each off case both
commands must report their precise unknown IDs. This is admission
only, not a natural advancement trigger or graphical client recipe-book
assertion.

The existing native quark-ladders scenario observes independently
registered iron and spruce block states, and demonstrates the spruce
H matrix: six sticks, one plank, four ladders. Each new arm first
observes both ladder registrations (eight states each), then executes
the same real Survival spruce matrix as an independent paid control:
hotbar slots 37/38, six right-clicks at 1/3/4/6/7/9, one plank left-click
at 5, output 0 shift-click. The wood recipe display remains admitted in
all cases. The separate plate recipe display is checked in default and
individual ladder-off only; module-off deliberately makes no assumption
about the separate plate gating candidate.

The next exact H iron matrix uses the corresponding nuggets and ingot.
All input slots are observed before output transfer. Default must pay
all six nuggets and one ingot and yield three real registered ladders.
Each off arm must observe empty output both before and after an attempted
shift-click, return all seven ingredients and yield no iron ladder.
Both block registrations remain present regardless of resource gate.
Deliberate fixture cleanup occurs only after each observed wood result,
before seeding the distinct iron matrix. The final world/player inventory
is not rebuilt at the second boot: repeat both registration observations,
the same recipe/advancement admission and exact iron input/output counts.
The off arms inspect the registered iron ladder count without assuming
that the gate removes its block, variants, or lifecycle.

## Future verification (authorized isolated matched runtime only)

Prepare the exact current held commit, engine gitlink, private matching
pack-dev host/bot and Quark package, then use three distinct fresh owned
run directories and actually free game/pack port pairs. An existing
supported disabled-updater/no-outbound environment is required. No
external media, unrelated launcher, public tunnels or weakened gates.
With the matching builds already available, from the repository root:

```powershell
./scripts/scenario.ps1 -Scenario tests/scenarios/quark-iron-ladder-recipe-default.txt -RunDir run/quark-iron-ladder-default-proof -Fresh -Keep -FailFast -NoCache -PackagedAssetsOnly -RequiredMmcCount 1 -Port 25565 -Seed 12345
./scripts/scenario.ps1 -Scenario tests/scenarios/quark-iron-ladder-recipe-ladder-off.txt -RunDir run/quark-iron-ladder-ladder-off-proof -Fresh -Keep -FailFast -NoCache -PackagedAssetsOnly -RequiredMmcCount 1 -Port 25568 -Seed 12345
./scripts/scenario.ps1 -Scenario tests/scenarios/quark-iron-ladder-recipe-module-off.txt -RunDir run/quark-iron-ladder-module-off-proof -Fresh -Keep -FailFast -NoCache -PackagedAssetsOnly -RequiredMmcCount 1 -Port 25571 -Seed 12345
python tests/fixtures/quark-iron-ladder-recipe-gates/verify.py run/quark-iron-ladder-default-proof run/quark-iron-ladder-ladder-off-proof run/quark-iron-ladder-module-off-proof
```

Sample ports are not reservations. Require three actual independent
scenario PASS results, all normal exits, exact host/bot/package identity,
full logs and retained exact configs. The separate verifier checks exact
config bytes, two-boot/save receipt and common package identity,
registration presence, exact named unknown recipe/advancement responses,
active display admission receipt counts and ordered read-only exact
item counts. The actual harness additionally verifies the specific
command admission, conditioned native item identities, matrix slot
contents and advancement selector. A successful raw checker alone
is not evidence of actual interactions or process exits. The synthetic
tests use invented logs only and never launch the game. No actual paid
or refused craft, normal cold run, graphical recipe-book, natural
advancement, original source playthrough, custody or broad parity has
been established by adding these files. The draft remains held for
matched actual acceptance.
