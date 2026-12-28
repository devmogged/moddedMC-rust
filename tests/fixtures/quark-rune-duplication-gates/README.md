# Quark ordinary rune duplication readiness

This is an authored **unrun** fixture for held PR #5773. It changes no
production code, resource or previous scene. Use three separate fresh
private worlds; never switch a saved world to another module configuration.

| Arm | Color Runes | Corundum | Admitted recipe | Wrong-grid control |
| --- | --- | --- | --- | --- |
| default | enabled | enabled | corundum | seven amethyst blocks |
| no-corundum | enabled | disabled | amethyst | seven stone blocks |
| runes-off | disabled | enabled | neither | seven amethyst blocks, ordinary paper center |

The two official Quark release refs 489 and 490 have byte-identical
ordinary recipes and advancements returned by the native #5773 resource
gate. Each arm checks both exact named recipe IDs, both corresponding
advancement IDs and the rune-template item before and after a cold boot.
The d06740eb RecipeGiveExecutor (69a7014f) enumerates actual matching recipe
display IDs; full non-vanilla advancement lookup is resource_key.rs
(ced40ed5). The admitted advancement is explicitly granted and then
tested with the actual native full-ID selector. Disabled resources use
exact named unknown responses, without inferring natural advancement
or graphical recipe-book presentation. With Color Runes off a direct
item command must report the exact template ID as unknown; the grid
instead uses the deliberately seeded ordinary paper carrier as a
negative control. No count query names an unavailable template item;
the final raw conditioned inventory check uses a literal absent ID.

The ordinary shaped resource requires seven surrounding materials
(slots 1/3/4/6/7/8/9), one conventional cobblestone (slot 2) and one
logical rune template (slot 5), producing two rune templates. The
existing quark-industrial-plates scene efd4cdb2 exercises the same 3x3
Survival menu/slot 37+ hotbar layout and output 0 shift-transfer.
The pinned engine crafting_screen_handler.rs (80e1debd) uses dynamic
shaped matching and registered result item/count, and closes the
input grid through drop_inventory/offer_or_drop_stack. Its actual
OwnedRecipeIngredient.match_item (recipe.rs 8d06aa1d) compares the
logical ID or effective item tag; the existing native corundum tag
1aafdbef and conventional d067 cobblestone tags cover the selected
inputs. The staged custom-data marker grammar is also used by the
existing Quark Abacus scene 7962ee0c.

In each arm an intentionally wrong grid observes exact empty output
before and after attempting the transfer. A free ordinary inventory
must return all seven materials, cobblestone and marked template or
paper, checked through read-only maximum-zero clear queries and
conditioned native NBT identities. The default arm uses the actual
other route's amethyst ingredients; with Corundum off no attempt is
fabricated to obtain potentially unregistered corundum items. Instead,
refuse a known stone grid and require the exact absent normal route
recipe/advancement receipts. With Color Runes off no paid grid is
attempted. The enabled arms deliberately clear the witnessed refunded
test inputs, seed a separate complete valid grid, then require the
two-output paid result, no remaining surrounding material/cobblestone
and absence of the distinct paid input marker from the resulting
template stack. The raw identity/count checks are not a claim about
all arbitrary user-supplied components or general crafting semantics.

The final paid output (or disabled returned paper and other inputs)
is not reseeded after the explicit save-all flush and normal stop.
The cold boot repeats exact admission/registration controls and the
same final logical item counts/conditioned marker check. Whole-log
terminal guards reject the named current native storage diagnostics
and bot/panic/registration failures after the final normal stop.
Actual successful runtime, process exit, cold storage persistence and
custody require complete independent scenario receipts; a raw regex
checker alone proves none of these.

## Future private matched runtime only

With exact current candidate, pinned engine d06740eb (or the separately
reviewed current pin), matching private host/bot/Quark package already
available and the existing supported no-outbound/disabled-updater
environment, use three distinct fresh owned run directories and free
game/pack port pairs. Do not fetch external media or create a public
relay. Example commands from the repository root (ports are not
reservations):

```powershell
./scripts/scenario.ps1 -Scenario tests/scenarios/quark-rune-duplication-default.txt -RunDir run/quark-rune-default-proof -Fresh -Keep -FailFast -NoCache -PackagedAssetsOnly -RequiredMmcCount 1 -Port 25565 -Seed 12345
./scripts/scenario.ps1 -Scenario tests/scenarios/quark-rune-duplication-no-corundum.txt -RunDir run/quark-rune-no-corundum-proof -Fresh -Keep -FailFast -NoCache -PackagedAssetsOnly -RequiredMmcCount 1 -Port 25568 -Seed 12345
./scripts/scenario.ps1 -Scenario tests/scenarios/quark-rune-duplication-runes-off.txt -RunDir run/quark-rune-runes-off-proof -Fresh -Keep -FailFast -NoCache -PackagedAssetsOnly -RequiredMmcCount 1 -Port 25571 -Seed 12345
python tests/fixtures/quark-rune-duplication-gates/verify.py run/quark-rune-default-proof run/quark-rune-no-corundum-proof run/quark-rune-runes-off-proof
```

Retain three independent actual PASS results, clean normal exits,
matched host/bot/package identity, full logs and exact staged config
pairs. The supplementary checker enforces the six ordered package
receipts, identical package SHA-256 and exact retained regular quark.mmc bytes matching
both boot hashes (the pinned runner permits only the ordinary host-created
mods/.cache directory as an extra direct entry, which is not traversed),
named recipe/advancement/item
refusals, active display counts, exact read-only item count order,
registration, save/stop chronology and native failure rejection.
The actual runner independently verifies the commanded slot layout,
conditioned identities and explicit advancement selectors. Synthetic
tests only use inert source and invented logs; they do not run a game.

This does not establish any graphical recipe book, natural advancement,
actual paid/refusal interaction, original-source runtime, cold behavior
or whole-module parity. Keep the PR held for matched actual validation.
