# Opt-in Refined Storage UTF-16 item-grid ordering (#46)

**Authored inputs and assertions only. This scene has not been run.** #5759's
ordinary tests qualify the item comparator, not actual client ordering.
Existing grid-search (bbae192f), portable-fluid-search (c4bd1872) and
fluid-registry-sort (6c7e8e40) scenes are untouched; they retain their own
search, paid and fluid sorting controls.

Use only independently verified matching 26.4.1 host/bot/harness, Companion
and Testkit (engine d06740ebd2739f98afb125ea2f076abf1cb89037) and one exact
ordinary package of this draft, the existing isolated stock profile and
graphical slot, exact artifact hashes, verified resource delivery, fresh
owned run root and unused loopback port. No personal launcher/profile or
external server. Outside automatic tests/client discovery; with separate
future authorization the existing harness accepts:

```text
moddedmc-harness client tests/fixtures/refinedstorage-utf16-item-sort/query.txt --subject <matching-pack-dev> --bot <matching-bot> --subject-mods <isolated-exact-pack-dir> --client-launcher <matching-isolated-launcher> --run-root <new-owned-run-root> --port <unused-game-port>
```

Five distinct vanilla item IDs are intentionally authored in a different
order from any expected view. Pinned SNBT parser a3fa8b2a accepts scalar
escapes (including four/eight hex-digit forms; actual parser tests
cacff21b); the actual native CustomNameImpl fb460f33 accepts string NBT,
TextComponent ff475393/short_form15483001 retains the scalar contents. The
native Disk encodes the actual item key and amount, grid_search.rs 4e13e7c
uses with_count with its original components, and the pinned vanilla wire
projection 23a80e12 preserves vanilla items/custom names. This is an authored
preimage, not a claim of actual name-entry or locale behavior.

Actual grid_view.rs d2a8dbe6 selects the ordinary fresh preferences and
controls [50,51,52]; grid_preferences.rs f6b5d908 defaults Quantity
ascending, the item sort toggle moves to Name, and direction toggles to
descending. Use the actual clicks and require both corresponding control
icons plus stock Testkit172f8522 read_screen include_item_properties
(lines 450–459/612–622) for each five ordered slots: actual vanilla ID,
quantity, and exact getHoverName().getString() value. Assert the following
cell empty in each view. Four items share quantity 2; the name `A` sorts
before `A` plus U+2003, then U+1F642, then U+E000. The latter two distinguish
UTF-16 natural order from UTF-8 scalar order. The item named `0` has
quantity 3 and is last under ascending quantity but first under ascending
name. The descending name view reverses the entire order. These are exact
client text/name and row observations, not font coverage or raster pixels.

Both completed-clock conditional PRE/POST receipts require the same five
typed named item records and amounts, no additional item records and empty
player inventory. Only menu preference clicks are authored; these can
change the synthetic player's saved sorting preferences, not item stock.
The matched future capture must retain complete raw server/client reports,
artifact identity, each exact row and control observation, both markers,
deferred rejection, and normal stop/save/drain. These predicates are not
whole-NBT equality or a general custody, payment, permission or restart
claim. Static checks are authored fixture scope only, and the original
issue #46 remains open.
