# Quark Iron Rod recipe gate readiness

This authored **unrun** fixture supplements the held Iron Rod default/
pre-End resource gate. Production code, both released recipe and
advancement pairs, and prior source/ordinary evidence are unchanged.
Three independent fresh private worlds are deliberately used: explicit
enabled with the pre-End setting absent (released default), enabled
with `usePreEndRecipe: true`, and module disabled with that option true.
Do not switch the configuration of an already persisted registry/world,
especially one containing an Iron Rod.

Both released recipes use the exact vertical one-column pattern and
one output. The default takes two iron ingots and one End Rod; the
pre-End alternative takes three iron ingots. The existing packaged
`c:ingots/iron` tag is exactly iron ingot (d67ca452). Each enabled arm
probes the active native recipe display ID with the current `recipe give`
command (that command checks the actual display list and sends the
recipe packet), and the excluded ID must report unknown. Current
dynamic advancement lookup uses the exact full ID (generated
advancement.rs0d707bce + datapack registration, resource key
ced40ed5); the excluded advancement must report unknown as well. An
explicit grant plus current selector checks the active advancement's
admission. This is not a natural advancement trigger or client recipe
book GUI assertion.

The real Survival matrix uses the existing industrial-plates
3x3 crafting-table grammar: hotbar slots 37/38, one item per center
column input 2/5/8, and output 0 shift-click. Input slots and the wrong
pattern's empty result are observed before attempting output transfer.
For the disabled arm, both patterns must refuse. For enabled arms,
the opposite pattern refuses with all input counts returned and no
rod output, then the active pattern pays its exact ingredients and
produces one real registered rod. A deliberate fixture inventory clear
only occurs before seeding each fresh matrix after the earlier observed
result. The final retained world/player inventory is not rebuilt at the
second boot: repeat display/advancement admission and exact item counts
in the same config. For disabled, retained last refused three ingots
rather than any nonexistent rod item lookup. No client-display carrier
or output slot identity is guessed; native ID/count is observed after
ordinary output transfer.

## Future verification (authorized isolated matched runtime only)

Prepare the exact current held commit, engine gitlink, private matching
pack-dev host/bot and Quark package, then use three distinct fresh owned
run directories and actually free game/pack port pairs. An existing
supported disabled-updater/no-outbound environment is required. No
external media, unrelated launcher, public tunnels or weakened gates.
With the matching builds already available, from the repository root:

```powershell
./scripts/scenario.ps1 -Scenario tests/scenarios/quark-iron-rod-recipe-default.txt -RunDir run/quark-iron-rod-default-proof -Fresh -Keep -FailFast -NoCache -PackagedAssetsOnly -RequiredMmcCount 1 -Port 25565 -Seed 12345
./scripts/scenario.ps1 -Scenario tests/scenarios/quark-iron-rod-recipe-pre-end.txt -RunDir run/quark-iron-rod-pre-end-proof -Fresh -Keep -FailFast -NoCache -PackagedAssetsOnly -RequiredMmcCount 1 -Port 25568 -Seed 12345
./scripts/scenario.ps1 -Scenario tests/scenarios/quark-iron-rod-recipe-disabled.txt -RunDir run/quark-iron-rod-disabled-proof -Fresh -Keep -FailFast -NoCache -PackagedAssetsOnly -RequiredMmcCount 1 -Port 25571 -Seed 12345
python tests/fixtures/quark-iron-rod-recipe-gates/verify.py run/quark-iron-rod-default-proof run/quark-iron-rod-pre-end-proof run/quark-iron-rod-disabled-proof
```

The sample ports are not reservations. Require three actual independent
scenario PASS results, all normal exits, exact host/bot/package identity,
full logs and retained exact configs. The separate verifier checks exact
config bytes for each case, each two-boot/save receipt and same-package
identity across all three, actual named unknown recipe/advancement
responses, active display admission receipt and ordered read-only exact
item counts. The actual harness additionally verifies the conditioned
native item identity, matrix slot and advancement checks; a successful
raw checker alone is not evidence of real interactions or process exits.
The synthetic tests use only invented logs and never launch the game.
No actual native paid/refusal, cold, recipe-book GUI, original source
playthrough, custody or broad parity has been established by adding
these files. The draft remains held for matched actual acceptance.
