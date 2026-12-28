# Quark three-module recipe advancement readiness

**Authored, unrun, isolated future acceptance only.** This supplements
the held Gold Bars, Chute and Redstone Randomizer resource-exclusion
product. The three current disabled-module paths already exclude their
items and recipes; the correction removes exactly the matching existing
recipe-book advancements with the same flag. No Rust or previous
scenario is changed by this fixture.

Run three **independent fresh** worlds/configurations. Every arm retains
its own identical configuration through two normal boots/stops:

| Arm | Gold Bars | Fortress replacement | Chute | Randomizer |
| --- | --- | --- | --- | --- |
| enabled | true | false | true | true |
| disabled | false | true | false | false |
| selective | true | false | false | true |

The opposed Gold Bars settings distinguish the existing module flag
from the independent fortress replacement option, but make no terrain
or generation assertion. Each arm also explicitly enables the
independent Grate module; its existing recipe
`quark:building/crafting/grate` (971c1568) and ordinary native
`minecraft:stick` provide unrelated recipe and item controls.
Current automation_catalogue.rs 6703a26d lines66–156 establishes the
Grate setting and its separate registration route. Do not infer actual
recipe data from a guessed vanilla recipe ID.

Each boot checks exact block registration state counts (Gold Bars 32
from the existing gold-bars scene, Chute 2 and Randomizer 12 from the
current native registrations), and the three exact current recipe and
advancement IDs. For an enabled module the conditioned natural
advancement selector must succeed **before** the explicit named recipe
command; the scenario never grants that advancement to a positive
actor. The prior current gold-bars scenario f51d4200 uses the same
selector. Pinned d06740eb player.rs 768950dd line5134 dispatches the
tick advancement trigger on the ordinary twenty-tick cadence,
trigger.rs 1994c4eb line1256 dispatches minecraft:tick, and the
selector option.rs b9427df9 lines425–451 and mod.rs 6bf0e986
lines585–600 parse and resolve the exact full ID and completed status.
The positive marker is produced only by that conditioned command.

Disabled modules require exact named unknown advancement, recipe and
item responses. The current resource_key.rs ced40ed5 uses a full
identifier lookup and the d067 EnUs b643e43f strings are exact
`Unknown advancement '%s'`, `Unknown recipe '%s'`,
`Unknown item '%s'` and `Unlocked %s recipe(s) for %s`.
RecipeGiveExecutor 69a7014f counts an exact matching display ID on a
command, not only newly unlocked recipes. Item argument c3fe6eaf and dispatcher 2b72fc6a lines556–590 send the
named semantic error separately from its optional parser-context line.
The negative grant command tests that the advancement isn't loaded; no negative query uses an
unavailable item parser to inspect inventory. A wrong but similar-name
resource is not an acceptable unknown receipt.

Each enabled item and the stick are individually fixture-granted only
on the first boot, with maximum-zero read-only clear counts and a
combined conditioned exact NBT inventory identity/count assertion.
Unavailable items remain absent by literal NBT selection. The cold
boot rechecks exact registrations/natural selector/resource
admission and retained item counts without regranting available items;
it may naturally award an advancement again and does **not** establish
that advancement progress itself persisted without re-award. This is
not paid crafting, chute custody, randomizer state/behavior,
fortress, GUI/recipe book or natural advancement behavior previously
observed in a real run. The older independent gold-bars, chute and
redstone-randomizer scenes remain intact and are not replaced.

Before proceeding in future, require a fresh owned checkout of the
exact candidate, its pinned d06740eb engine, a compatible known local
offline host/bot/Quark build and safe isolated test environment. Do not
acquire external media or use a normal user world. The existing
PowerShell runner stages and hashes the exact package at both boots;
retain the full scenario logs, exact configuration and independent
artifact identity. Use three distinct **absent owned** run paths and
actually free local ports (examples, not reservations):

```powershell
./scripts/scenario.ps1 -Scenario tests/scenarios/quark-disabled-advancement-trio-enabled.txt -RunDir run/quark-adv-trio-enabled -Fresh -Keep -FailFast -NoCache -PackagedAssetsOnly -RequiredMmcCount 1 -Port 25565 -Seed 12345
./scripts/scenario.ps1 -Scenario tests/scenarios/quark-disabled-advancement-trio-disabled.txt -RunDir run/quark-adv-trio-disabled -Fresh -Keep -FailFast -NoCache -PackagedAssetsOnly -RequiredMmcCount 1 -Port 25568 -Seed 12345
./scripts/scenario.ps1 -Scenario tests/scenarios/quark-disabled-advancement-trio-selective.txt -RunDir run/quark-adv-trio-selective -Fresh -Keep -FailFast -NoCache -PackagedAssetsOnly -RequiredMmcCount 1 -Port 25571 -Seed 12345
python tests/fixtures/quark-disabled-advancement-trio/verify.py run/quark-adv-trio-enabled run/quark-adv-trio-disabled run/quark-adv-trio-selective
```

Require independent actual scenario PASS results, all six successful
normal starts/stops, the conditioned selector and inventory observations
and independently identified matched host/bot/package. The supplementary
raw receipt verifier checks exact ordered per-module marker windows,
named unknowns and command results, exact registration state counts,
both save receipts and normal stops, both package hashes and retained
regular package file, exact configuration bytes and same archive
across all three distinct arms. Only an ordinary nonreparse host-created
`.cache` directory is additionally allowed in retained `mods` (no
traversal). Terminal guards reject existing native storage failures,
panic/registration/carrier or bot failures including late output.
The verifier relies on actual complete runner PASS and exact authored
commands for the underlying conditioned NBT/source observations;
synthetic logs never establish actual admission, natural advancement,
inventory, cold-save or gameplay. No fixture has been run here. Keep
the draft held for the corresponding actual matched runtime.
