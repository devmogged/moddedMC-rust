# Opt-in Refined Storage localized count query (#46)

**Authored inputs and assertions only. This scene has not been run.** The exact
source candidate is #5753; its ordinary tests qualify the parser only. The
existing `tests/client/refinedstorage/grid-search.txt` (bbae192f) and
`portable-fluid-search.txt` (c4bd1872) remain unchanged and retain their
separate transfer, paid portable-grid and restart controls.

Use only a matching, independently verified 26.4.1 host/bot/harness,
Companion and Testkit (engine d06740ebd2739f98afb125ea2f076abf1cb89037), one
exact package of this draft, the existing isolated stock profile and
graphical slot, verified hashes and resource delivery, a fresh owned run root
and unused loopback port. No personal launcher/profile or public server.
This scene is outside automatic tests/client discovery; with separate future
authorization the existing harness accepts:

```text
moddedmc-harness client tests/fixtures/refinedstorage-localized-count/query.txt --subject <matching-pack-dev> --bot <matching-bot> --subject-mods <isolated-exact-pack-dir> --client-launcher <matching-isolated-launcher> --run-root <new-owned-run-root> --port <unused-game-port>
```

The current Testkit.java (172f8522, lines 2297–2310) parses the supplied string,
calls the actual active screen's charTyped for each Unicode code point and
rejects a declined character. The expected event count is explicitly checked
after every entry. The actual focused edit value from Testkit readScreen
(lines 506–510) must exactly equal the authored Unicode query after its
render wait. Each focus/clear is independently followed by an empty focused
edit and the complete distinct unfiltered item (3 entries) or fluid (2
entries) view before another query, so unchanged results or an accepted but
dropped character cannot qualify. These are client text and view observations,
not a server query acknowledgement. CatalogueSearch.java (fdb78c4a) permits ordinary text by
default, debounces actual changes and submits the full text; NativeScreens.java
(9aed5c3a) sends the actual UTF-8 search payload within bounded UTF-16 length.
JSON Unicode escapes here author the same text, not a conversion into an
ASCII query. Actual stock edit-box acceptance of all these code points must
succeed; any declined character is a failure, not a parser success receipt.

The fixture opens one real stationary Grid using the existing SearchScreen
coordinates, checks the expected diamond/iron results for ASCII, Arabic,
Devanagari, mixed and fullwidth decimal queries, rejects a decimal, immediate
suffix, beyond-signed-long integer and supplementary digit, then proves a
valid query recovers results. Slot 48 changes to the distinct fluid view;
two buckets of water stored as 2000 mB are exactly 162000 Fabric search units
(grid_search.rs 4e13e7c). The historical query syntax, both ASCII and localized
count equivalents, out-of-range filter, invalid suffix, supplementary
negative, and valid recovery must all produce the authored visible results.
The scene does not claim a locale change, broad Unicode input parity, item
transfer, payment or text raster.

The two completed-clock, conditional server PRE/POST receipts require the
same three typed item amounts, both typed fluid amounts, no extra list
entries, and an empty player inventory. These are selected typed stock
observations, not full NBT equality or general custody/transaction proof.
No inventory or resource-transaction click is authored after setup; only
the existing resource-view toggle. Preserve the complete real client/server
reports, package identity, actual per-action responses, both exact marker
receipts in order, deferred rejection check and normal stop/save/drain.
The static test checks authored steps, not gameplay or package provenance.
Neither a green ordinary test nor a previous unrelated scene qualifies
actual matched client acceptance. #46 remains open.
