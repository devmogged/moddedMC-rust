# Opt-in Backpacks fresh sort preference (#204)

**Authored readiness only; no scenario has been run.** Native source
and ordinary test scope in #5778 set Name only when a verified fresh
carrier is bound; existing explicit Count and legacy missing settings
remain unchanged. This separate fixture intentionally uses ASCII names
on ordinary cargo. It does not depend on the independent Unicode Name/
Mod comparison candidate #5774 or claim its acceptance.

Use one matching independently verified 26.4.1 host, bot, harness,
Companion and Testkit (engine 8619917b0f2ba9c49119889b81b03e6a001c09d1),
one exact package of this draft, verified artifact hashes and resource
delivery, existing isolated graphical slot, fresh owned run root and
unused loopback port. No personal profile, existing world or public
server. Outside automatic tests/client discovery; with separate
future authorization use the existing graphical grammar:

```text
moddedmc-harness client tests/fixtures/sophisticated-backpacks-fresh-sort-default/scene.txt --subject <matching-pack-dev> --bot <matching-bot> --subject-mods <isolated-exact-pack-dir> --client-launcher <matching-isolated-launcher> --run-root <new-owned-run-root> --port <unused-game-port>
```

The existing historical `tests/client/sophisticated-backpacks-bulk-settings.txt`
(19516f44) demonstrates actual ordinary netherite bag use, slots82/83
for hotbar1/2 and bag slots0/53, No Sort navigation slot51/back45 and
a normal cold reopen. Current menu.rs5861d8c5 lines1107–1115,1337,1549
authors the actual comparator names at bag main slot52 and No Sort
settings slot49. Current linked.rs control_icon supplies each name as
the raw custom-name component; Testkit's existing include_item_properties
read_screen reports getHoverName at /slots/N/properties/name. Native
SortMode.next already cycles Name -> Mod -> Count. The scene observes
these actual controls and normal click ACK steps, not fabricated
server settings.

One authored marked unbound netherite bag and two named marked vanilla
stacks (seven Zulu gold ingots and two Alpha iron ingots) start in the
actual selected Survival actor's hotbar. The fresh marker verifies the
bag has no moddedmc:data. Opening must show Sort by Name, empty bag
entries and cursor, and the actual cargo. Transfer both complete stacks
through ordinary UI clicks. Observe their initial Zulu/Alpha order,
then actual Name sort Alpha/Zulu. Choose Count explicitly via Name ->
Mod -> Count controls, return to the main menu, require the prior order
before a distinct Count sort and then Zulu/Alpha. Close normally and
check the marked bag remains the sole carried item with populated
identity; no forged saved cargo.

Cold normal restart/reconnect must retain explicit Count and both
actual cargo rows. No server state or inventory is rewritten after
restart. Real normal clicks return both named/count stacks to their
original actor slots with the bag rows and cursor empty. Completed-clock
conditional markers check exact selected slot, actor, logical IDs,
marks, quantities, fresh identity absence and subsequent identity
presence and no extra actor entries. Three raw data-get observations
require an eight-value ByteArray using current data.rs65a12036 L113–132
and the actual existing data path. After the actual run, check the generated stock harness report:

```text
python3 -B scripts/verify_backpacks_fresh_sort_receipt.py <run-directory>/report.json
```

The verifier compares all three full eight-byte, nonzero identities in the actual TestClient command responses, not later historical console matches. Wrong actors, extra or incomplete replies, differing identities and incomplete reports fail. A pass says the same physical carrier identity was observed across the three checked phases; it is not whole-NBT or general custody proof. Keep the raw report and both console logs with exact artifacts.

Require all actual acknowledged UI observations, four conditional
markers, exact ordinary actor cargo receipts, terminal deferred log
guards and normal stop; graphical restart/stop owns saving (no direct
save-all). Pure static test only checks authored fixture shape. No
actual GUI, gameplay, rendering, custody or payment claim, and no
broad #204 acceptance before the matching isolated client run.
