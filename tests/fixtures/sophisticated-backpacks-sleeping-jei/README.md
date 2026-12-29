# Actual mixed-wool Sleeping Upgrade JEI control (#2700)

**Opt-in fixture and offline receipt checker only. This client scene has not been
run.** A passing synthetic/source check is not a game observation or release
qualification.

The original issue requires the **actual JEI transfer button**, not another
manual mixed-wool craft. Upstream 3.26.26 release change
`88cc4bb42413439f5f7e2a718a7ae7e7efe49276` corrected its mixed-wool Sleeping
Upgrade JEI transfer. Our existing `tests/scenarios/sophisticated-backpacks-sleeping-missing-wool.txt`
and `tests/client/sophisticated-backpacks-sleeping-color-paid.txt` remain
unchanged; their manual craft/paid controls cannot establish this receipt.

Current native source uses recipe key `sophisticated-backpacks:sleeping_upgrade`
(25ef35ca; three independent wool-tag positions and one upgrade base) with
logical item `sophisticatedbackpacks:sleeping_upgrade`. Its current finisher
(sleeping.rs 9b61db73) preserves the exact matching color or returns the plain
result for mixed wool. Current stock logical upgrades are carried by paper;
Testkit uses the real carrier item and separate ITEM_MODEL field, not a
guessed logical registry ID.

## Required exact future matched kit

Use a fresh owned, isolated Survival run on an exact source-matched native
Backpacks package, matching host/bot/Companion/Testkit and engine
`8619917b0f2ba9c49119889b81b03e6a001c09d1` (current 26.4.1). Independently retain
the source and build/artifact SHA-256 identities, the exact client runtime and
the complete stopped report/console. No other port needs to be loaded. Use an
authorized isolated source-mode stock client with Java 25, the matching Fabric
API/runtime (current companion/gradle.properties 26.4.1/Fabric API
0.170.0+26.4.1), matching JEI 32.5.0.18 runtime and its own declared
dependencies provisioned locally. Both Companion and Testkit current
build.gradle files compile against the exact 26.4.1 JEI API 32.5.0.18. Do not
substitute the old 26.3 JEI profile or infer transitive dependency versions.

The existing source-mode Testkit passes an explicitly owned optional runtime
JAR list through `MODDEDMC_TESTKIT_EXTRA_MODS` (platform path separator).
The existing prebuilt v1 launcher rejects extra client mods, so its bundle
alone is not sufficient. No credential, shared user profile, network
download, or external artifact acquisition is part of this fixture.

Future authorized run only, outside automatic discovery:

```text
moddedmc-harness client tests/fixtures/sophisticated-backpacks-sleeping-jei/mixed-wool.txt --subject <matching-host> --bot <matching-bot> --subject-mods <exact-owned-backpacks-package-dir> --client-launcher <matching-isolated-source-mode-launcher> --run-root <fresh-owned-root> --port <unused-loopback-port>
```

## Discriminating observations

1. On the real 3x3 table, the first independently paid matching-red craft
   follows the existing authored eight click steps and produces exactly one
   colored upgrade with the typed server color 11546150. It becomes the
   genuine JEI R-key recipe-search anchor and stays in hotbar slot 1. No
   preauthored Sleeping Upgrade result is given.
2. The held fixture supplies exactly one each red, blue and yellow wool and
   a second upgrade base. The authored server markers fence the exact paid
   input slots, prior real colored product and otherwise empty inventory;
   the table is empty. Give only the exact native recipe-book entry so the
   real server-supplied JEI catalog can display it. This grants a recipe, not
   an item or result.
3. Use actual R on the previously crafted upgrade. Testkit's existing
   JeiScreen (858a1dec) requires the actual visible layout for the exact key,
   checks transfer availability and sends the real UI side-button click.
   Companion's existing JeiBookTransfer (1f6572af) observes real ingredient
   alternatives and requests the server's placement. If the exact visible
   layout/transfer button is unavailable, this run fails; do not silently
   replace it with manual clicks or a managed recipe route.
4. Read the untouched crafting screen immediately after the real click.
   Require exactly three one-count wool cells, their raw multiset equal to
   red/blue/yellow in any order, one logical upgrade base in the middle,
   one logical output, no other grid/cursor contents, and the first colored
   anchor still present. The report checker below validates the raw multiset
   without an inferred ingredient order. The server marker then requires
   the three paid wools and second base to have left the player's inventory.
5. Pick up the actual result directly and place it in the now-empty hotbar
   slot 2; no manual ingredient edits occur after transfer. Require the
   grid/cursor empty, the first colored product unchanged, exactly one new
   plain logical upgrade without the color field, and all four paid
   ingredients absent. Finish through the existing render-error check,
   normal disconnect and deferred full stopped-console log assertion. This
   rejects known pinned native map/chunk/entity/region save errors even if
   the wrapper reports a normal exit; it does not create a durability test.

A later check must read the report from that exact actual stopped run:

```text
python3 scripts/check_backpacks_sleeping_jei.py <owned-stopped-run>/report.json
```

The checker requires every exact authored step to pass, the actual handled
JEI action, raw untouched-grid class/index/count/multiset/model fields,
server marker receipts and terminal check. It does not produce game data,
verify an unrelated copied report's provenance, or establish crash/cold
durability, original visual behavior, transport, full inventory/ground-drop
equivalence or the broader upstream version update. Retain and independently
verify the raw complete console and matched artifact receipts. The pure tests
are explicitly synthetic. #2700 remains open pending actual matched JEI
qualification and remaining release review.
