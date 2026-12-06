# Compass server settings

The native port reads separate JSON files under `config/compasses/` when
the mod registers. Missing files use the release defaults. Invalid JSON, unsupported keys, and out-of-range values reject registration with an
explicit log message. Restart the server after changing these files.

`naturescompass.json`:

```json
{
  "biomeBlacklist": [],
  "maxNextSearches": 25,
  "radiusModifier": 2500,
  "sampleSpaceModifier": 16,
  "maxSamples": 50000,
  "displayCoordinates": true,
  "allowTeleport": true,
  "defaultXpLevels": 0,
  "perBiomeXpLevels": [],
  "compassDurability": 0
}
```

`explorerscompass.json`:

```json
{
  "structureBlacklist": [],
  "maxNextSearches": 100,
  "maxRadius": 10000,
  "maxSamples": 100000,
  "displayCoordinates": true,
  "allowTeleport": true,
  "defaultXpLevels": 0,
  "perStructureXpLevels": [],
  "compassDurability": 0
}
```

Patterns match the entire namespace-qualified registry ID: `*` matches any
number of characters, and `?` matches one. Both compasses also hide direct
entries tagged `c:hidden_from_locator_selection` in the respective
`worldgen/biome` or `worldgen/structure` registry. Explorer's group membership
remains the structure set's full ordered membership, including hidden or
blacklisted members, matching upstream group search. A group is offered
through a visible first-group member.
Patterns support lowercase resource-ID characters and the documented
wildcards; arbitrary Java-regex syntax is rejected explicitly rather than
silently misinterpreted.

Both compasses accept `maxNextSearches` from 0 through 10,000. Zero disables
find-next. The defaults are 25 for Nature and 100 for Explorer.
The mod checks the host's stack data capacity when the configured history
can exceed the legacy 1 KiB limit.

Nature's biome-size multiplier is 4, as in upstream 3.3.1. The two modifiers
accept 0–1,000,000. A zero radius or sample-space modifier disables search.
Nature's sample cap accepts 0–1,000,000; Explorer's 0–100,000,000 and
radius 0–1,000,000. Explorer uses a strict sample cap and excludes radius
from ring search, except that radius zero disables searching entirely.
Nature uses an inclusive sample cap: `maxSamples: 0` still permits the
origin column probe. Explorer's zero sample cap permits no candidates.

With `displayCoordinates: false`, the stock-client dialog and result
message omit coordinates. The vanilla lodestone tracker remains on the item
so the needle can point to the target.

The stock-client dialog reports horizontal distance for a found target in
its original dimension. In another dimension it explains why the needle
cannot be followed. The stored target remains attached to its original
dimension until a new search or sneak-use reset. This avoids suggesting a
structure exists at the same coordinates in an unrelated dimension.
Every ordinary item use now reconciles the saved needle state even when
the current dimension has an empty or unavailable target catalog. The
legacy MCc1/MCc2 formats remain readable. MCc3 adds a two-byte
per-stack successful-search wear count when durability is enabled.
Malformed identifiers,
inconsistent status/history, and coordinates outside the host's supported
tracker bounds are rejected. An invalid terminal worldgen result is
converted to a failed search, not a false success.

Both compass models use the vanilla spawn needle while idle and switch to
the lodestone needle when the exact saved tracker is present. Clearing a
target removes the component with the saved search data. The stack keeps
its registered item-model ID so the host can still resolve it during
inventory actions. The tracking client scenario checks both search menus,
the found tracker across a restart, and the wear bars when durability is enabled.

Dialogs use short-lived, single-use page tokens independently of the
durable stack nonce used for inventory compare-and-replace. Navigation
rotates the page token without writing the stack. Only the displayed page's
choices and adjacent navigation actions are accepted. Opening or resetting
another compass supersedes the old dialog, not the other stack's search.
Page navigation revalidates the current visible catalog and ordered group
membership. If the host's live registry changes, reopen the compass.
Selecting a displayed group or retrying its found member cannot silently
switch to a changed membership or another first-registered group.
Using a searching compass explicitly reports its target and the live
worker's completed sample count and rounded search radius (500 blocks
for Nature, 250 for Explorer). Explorer reports the furthest sampled
chunk on the active worker, including ring workers. A concurrent in-flight probe may report
only the target. No per-tick network updates or inventory writes are
performed just to display progress.

An exhausted search saves its final sample count and the last sampled
position's rounded radius on the
stack. The next use and the held-item display can report the radius after a
restart. Nature's Compass also displays the sample count, as in the release.
An interrupted or unavailable search has no completed-search statistics.
The Nature exhaustion fixture uses a zero sample cap to exercise the origin
column and check the failed search's one sample after restart. The Explorer
absence fixture checks the persisted radius and absence of a tracker.

The companion draws tracking over the world. Set per-mod preferences in
`config/moddedmc-held-item-hud.properties` in the client instance, using
`naturescompass` or `explorerscompass` as the key prefix. Restart the client
after editing the file.

```properties
naturescompass.overlaySide=LEFT
naturescompass.overlayLineOffset=1
naturescompass.displayWithChatOpen=true
naturescompass.fixBiomeNames=true
explorerscompass.overlaySide=LEFT
explorerscompass.overlayLineOffset=1
explorerscompass.displayWithChatOpen=true
explorerscompass.translateStructureNames=true
```

Use `LEFT` or `RIGHT` and a line offset from 0 through 50.

These are native-port settings, not drop-in NeoForge TOML files.
Durability accepts 0–10,000 successful searches. Zero disables wear.
With positive durability, successful non-creative results atomically
update the custom wear count alongside the search data and tracker.
Failures, canceled jobs, creative successes, and sneak-reset do not
consume or restore wear. A broken compass remains in inventory but
cannot start a search; the shipped shapeless recipe (mod compass plus
one vanilla compass) produces a fresh compass with no history or wear.
The Fabric companion displays the custom wear count in the item bar. The
dialog and successful search also show remaining uses.

XP charging uses the shared exact-stack and XP-level transaction introduced
by #51. Costs accept 0–3 levels, including explicit zero-cost overrides.
A search charges at admission, even when the search later fails; creative
players are exempt and navigation/reset are free. Insufficient levels or
stale stack identity leave the original stack, tracker, XP and wear unchanged.
Positive costs reject registration only if the host lacks the debit extension.
The parsed XP policy uses declaration order for
overlapping distinct globs and the last value for repeated identical
patterns; Java's HashMap iteration order is unspecified.
Teleport defaults to enabled when the host supports permission-checked landing.
Set `allowTeleport` to false to disable the menu action. Listed operators can
teleport with either compass. Nature's Compass also honors its explicit named
permission. The server rechecks the held stack and permission when it moves the
player. Travel stays in the saved target dimension and requires a loaded, dry
standing position near that dimension's sea level.
The stock-client dialog lists the global filtered registry in canonical ID
order with generating-dimension tooltips. Targets outside the active dimension
or without locatable placements are visible but cannot start a search or
consume XP. A failed global snapshot refuses the menu.
