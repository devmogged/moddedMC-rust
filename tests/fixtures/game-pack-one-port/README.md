# Future isolated one-port cold/warm receipt (#2629)

**Source/synthetic readiness only; no new client, server or tunnel run.**
The existing [one-port counter scene](../../client/game-pack-one-port.txt)
and its authored witness staging script are unchanged. With matching
merged engine and Companion, the scenario's one-tunnel-pack directive
uses a fixed, deliberately refused loopback HTTP address
(http://127.0.0.1:1/unreachable-pack.zip). The harness actually refuses
startup if its preflight TCP connection to that address succeeds.
The pinned client pack-manager probe then observes that exact offer
after both accepted reloads, and the actual scene observes the cold and
warm translated content and clean renderer diagnostics.

The prior #4127 real local TCP and candidate graphical controls and
#4833 cold archive optimization are historical, exact-build evidence.
They are not a fresh current-main or real public Playit result.

## When an independently authorized, source-matched run exists

Use the ordinary isolated harness and the existing [Companion guide](../../../docs/COMPANION.md).
Verify exact host/engine/Companion/testkit binary and source provenance,
the separately authorized complete runtime/profile, a fresh absent owned
run and cold client cache, just the normal staged counter variant A,
and an unchanged server/cache through the same client's reconnect. Do
not bypass build, disk, slot or consent controls. Retain the whole owned
run after clean stop, not just selected lines. Then use:

~~~text
python scripts/check_game_pack_one_port.py <owned-run-directory>
~~~

The offline checker requires exact actual complete PASS source steps,
one server boot, two same-client join/reconnect states around the actual
disconnect, the two real active/reloaded pack IDs derived from the exact
refused URL, both translated content receipts, and clean reload/render
diagnostics. It requires both actual Companion configuration-answer
epochs to negotiate the same hashed **game transport** and verify the
same manifest, without HTTP or ZIP fallback. Both native DEBUG
"Configuration game pack loaded" receipts must precede their respective
TestClient join, with the actual first leave between them and distinct
connection IDs.

The real generated local manifest bytes must hash to the client's
verified manifest, and the retained archive index must tie its ZIP
SHA-1 and SHA-256 identifier to the actual offer and local ZIP file size.
Only metadata is read; the ZIP is stat'ed, never opened or rehashed.
The native counter reports requests and **framed configuration payload
bytes**, not total network/WAN bytes or raw uncompressed asset bytes.
For this strict fresh/no-retry control, compare the exact first count and
bytes against the manifest plus each unique asset (one 12-byte frame
header per 64 KiB chunk, including the empty-object frame). If the
matching merged hashed archive-slice capability and cold eligibility
actually apply, use the corresponding bounded 4 MiB slice sizes instead.
The unchanged reconnect **must** report zero requests and zero payload
bytes. This checks a complete expected aggregate receipt, not independent
packet decoding, cryptographic log authenticity, or a new whole-ZIP-only
delivery capability. A different/missing or positive warm count remains
unqualified, not a reason to relax the gate.

Only fixed bounded local owned report/log/metadata paths are read;
symlinks/reparse paths are refused. No relay, web request, original
asset/media/JAR, screenshot pixels, installer or game is accessed by
the checker. Synthetic tests exercise invented logs and manifest
metadata, not actual game behavior:

~~~text
python -m unittest discover -s scripts -p 'test_port_game_pack_one_port.py'
~~~

## Separately remaining public acceptance

This exact control deliberately uses localhost, not a public relay.
#2629 still requires an independently authorized actual public Playit
one-tunnel cold join and reconnect: same source-matched host and
Companion/client across the pair, a single game relay with pack HTTP
inaccessible from that client, actual consent and full successful
reload/content witnesses, matching offered pack/manifest and native
per-connection counters, and unchanged warm cache. Record the actual
eligible current complete pack/distribution identities and distinguish
hashed delivery from any other supported route. Do not infer today's
full-pack eligibility from the small counter fixture or either
historical proof, and do not start a relay or publish an installer
merely to obtain these receipts. Keep #2629 open.
