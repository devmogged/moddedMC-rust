# Future stock recipe-book revision receipt (#4781 / engine #616)

**Not qualified.** One explicitly approved partial attempt is recorded below. This
fixture is outside the ordinary `tests/scenarios` dispatch. The app engine gitlink
at preparation (`876ed03c`) predates
engine #605 and #616. Do not run this against that pin or use it to change the
production pin. A future explicitly approved test must use a separately qualified
app engine gitlink containing **both** merged commits:

- #605 `5b25768eaadcfc61cc35efb7fd282d6c231adcc3` (dynamic stonecutting display).
- #616 `3e6200389c376cad8a088232e4e115957aa5f4a6` (encoded book cache keyed by
  revision, replace mode and Java version).

The previous [#605 exact hosted proof](https://github.com/devmogged/moddedMC-rust/actions/runs/51879979598/job/160396987689)
qualified the frozen older package, not a recipe reload or #616. The separate
mixed-selection attempt in #3790 remained red before selection; it is not replayed
here. This neutral test uses synthetic vanilla items, no Legendary package,
original JAR, model, media, GUI, brewing or performance workload. It does not
claim the broad #4781 checklist is complete.

## Retained partial attempt (not acceptance)

The single approved [#5245 proof](https://github.com/devmogged/moddedMC-rust/actions/runs/52038025229/job/160900006146)
ran from app source `7d766cbeb222cb4e66aba181742dbf99a8633c6f` (synthetic
checkout `9abb83d865701751598f0f8871dfe6e5ba421611`) at engine pin
`5a0f20840def9c1ab13fd3bcf5dbe5e09b854b4c`, using the exact restored
owner `88f0fd701872a546fa4397f1c32cd177595d2f78` host/bot pair. Ordinary engine
tests and the five synthetic reader tests passed.

There were **35 positive scenario acknowledgements** before the first failure:
initial A and its two real joins, wildcard/named command responses, warm-A
fence, the exact Survival inventory preimage, and actual stonecutter ACK/menu.
Both wildcard commands reported 1,353 unlocked recipes; that is not a decoded
wire-book count. The native inventory assertion succeeded and printed
`[bot] expect inventory ok slot 29 crying_obsidian 2`, but the scenario's next
anchored await required `minecraft:crying_obsidian 2` and timed out. This
identifies the fixture's printed-receipt spelling mismatch, not a native recipe
diagnosis or a successful paid output.

Raw scenario log SHA-256:
`89ea80a1ea537167c6cba21697b1b08a51449887b6ceba5a76c402bdd8b12d3c`.
Only warm-A produced a packet capture (SHA-256
`9bda3f107ce8384d3dfe54180b6dddf7e53e76ea3d9ae35cc4294eda90db2dcd`);
it was not decoded. Paid stonecutting/crafting, revision B, warm-B and cold
restart, and the complete four-capture verifier were **not reached**. No
successful full receipt or actual post-run isolation check is claimed.

The temporary workflow was removed. The source-only matcher correction accepts
only the same full vanilla item ID with or without the literal `minecraft:`
formatter prefix, retaining all exact bot inventory requests and quantities.
No runtime replay is authorized by this correction.

## Observable gates

- A base pack gives a named two-yellow-glass stonecutting result from one
  crying obsidian. A later enabled overlay replaces the **same recipe key**
  with a three-cyan-glass result. No other recipe key or display count changes.
  This rejects a stale same-count/same-key compiled book. An unrelated two-input
  shapeless green-terracotta crafting result is
  constant in both revisions. A missing recipe key must emit no book update.
- Actual native join/full replace, `/recipe give *` full append, single give,
  take, identical re-give and unrelated single craft unlock are individually
  fenced; the named recipe display ID must agree within the actual received
  full/append catalog. The primary remains connected across the datapack reload.
  A separate fresh Java 26.3 player in each warmed revision must receive the
  same full and append chunk bytes. The cold server must load revision B and
  preserve its catalog semantics; cold runtime ID ordering is not assumed.
- Wait for the actual server join announcement (engine sends full book before
  announcement) and completion of the stock `minecraft:recipes/decorations/crafting_table`
  tick advancement. The separately captured actual startup grant must equal the
  decoded stock crafting-table entry, whether it arrives before or after the
  full send. No hardcoded display number or removed startup frame.
- The real stonecutter input/update-recipe choice consumes exactly one of two
  given crying obsidian for A and the remaining one for B. The unchanged
  crafting-table result consumes one of each amethyst shard and clay ball in
  each revision. Both real output counts, physical menu payment, player NBT,
  no loose items, and final cold persistence are required. These are not a
  graphical recipe-book or generic `SPlaceRecipe` selection proof. No recipe
  is installed or modified outside the synthetic fixture.
- Capture four unique connection names with one actual complete fence each.
  `verify.py` decodes every entry boundary in the received stock-sized book
  (including shaped,
  shapeless, furnace, stonecutter, named slots, stack templates, group/category,
  holder sets and flags), rejects unknown/nonstock stack components, malformed
  framing and unexpected command-phase frames, checks exact full/append and
  named incremental entry bytes, and keeps unrelated actually awarded stock
  recipes distinguishable during payment. All phase delimiters are exact plain
  Java 26.3 NBT string SYSTEM_CHAT packets. It is not sufficient simply to
  observe the command's console response. Identical externally received cache
  payloads do **not** prove internal cache-hit counts or performance. The
  decoded receipt is not an independent enumeration of every vanilla registry
  recipe; a consistent omission outside the tested keys is not excluded.

## Future execution contract (not authorized by this file)

Before any live use, record the exact app checkout, qualified engine gitlink,
same-source host/bot binaries' SHA-256, protocol registry file SHA-256,
both fixture packs, scenario and reader hashes. Verify the two engine merge
commits are ancestors of the actual pinned build. Use the current matching
stock `pack-dev` and `moddedmc-bot` with recipe sending enabled for Java 26.3
protocol 777, not the old app pin or an arbitrary substituted host.

In a new owned checkout and capture directory, confirm the isolated `run/`
case and all four `bot-*.packets` are absent. Stage no .mmc, JAR, raw mod,
resource overlay or protected source files. In this zero-mod stock case
`-PackagedAssetsOnly` requires a positive archive count and is not applicable;
instead the future operator must confirm a clean private run/checkout and
metadata-only absence of original JAR files in the runner's common checkout
cache and cache ancestors; disable the host's local release-asset fallback
with `MODDEDMC_PACKAGED_ASSETS_ONLY=1`, clear inherited
`MODDEDMC_ASSET_JARS`, use `-NoCache -Keep -FailFast`, and inspect actual
fallback/load diagnostics. Never fetch/hash original JAR contents. This is
not the #5058 positive-archive receipt. Do not use `-Fresh` on an existing world.

When authorized, from the fresh capture directory, use the existing console
scenario runner with explicit isolated loopback port, `-Seed 23410`,
`-ViewDistance 4 -DefaultSimulationDistance 4 -Compression`, exact
`-Exe` and `-BotExe`, and explicit
`-Scenario tests/fixtures/recipe-book-revision/scenario.txt` (or its absolute path).
Set `MODDEDMC_BOT_CAPTURE=1` and `MODDEDMC_BOT_HARNESS=1` for that isolated
process. Main's current capture writer emits `bot-NAME.packets` into the
runner's inherited working directory, so each unique participant opens one
final fence. Revmain's cold reconnect deliberately does not open a second
fence (the earlier file is not overwritten). The four actual captured files
must all come from that one scenario, and the scenario's complete success,
raw log, package-free world and receipt hashes are independently mandatory.

Only after the actual scenario has passed, validate those exact four files:

```sh
python3 tests/fixtures/recipe-book-revision/verify.py "$owned_capture_dir" \
  engine/pumpkin/assets/packets.json engine/pumpkin/assets/items.json
```

Ordinary Scripts CI runs the offline synthetic controls through
`scripts/test_port_recipe_book_revision.py`; this does not launch a server.
They can also be run separately:

```sh
python3 -m unittest discover -s tests/fixtures/recipe-book-revision -p 'test_verify.py'
```

No new instrumentation/endpoints, engine changes, default gate modification
or complete matching runtime acceptance is asserted by this readiness fixture. Retain any future exact failure and determine its cause; do not
silently filter extra command frames or retry a held test.
